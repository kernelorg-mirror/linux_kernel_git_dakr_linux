// SPDX-License-Identifier: GPL-2.0

use proc_macro2::{
    Span,
    TokenStream, //
};
use quote::{
    format_ident,
    quote, //
};
use syn::{
    parse::Parser,
    spanned::Spanned,
    visit_mut::VisitMut,
    Attribute,
    Expr,
    FnArg,
    GenericArgument,
    Ident,
    ImplItem,
    ImplItemFn,
    ItemImpl,
    Member,
    Meta,
    PathArguments,
    Result,
    Type, //
};

struct Table {
    field: Ident,
    handle: Option<Ident>,
}

fn table_path(expr: &Expr, tables: &mut Vec<Table>) -> Result<()> {
    match expr {
        Expr::Path(path) if path.path.get_ident().is_some() => {
            tables.push(Table {
                field: path.path.get_ident().unwrap().clone(),
                handle: None,
            });
        }
        Expr::Field(field) => {
            table_path(&field.base, tables)?;
            if tables.last().unwrap().handle.is_none() {
                return Err(syn::Error::new_spanned(
                    &field.base,
                    "expected an ancestor handle",
                ));
            }
            let Member::Named(name) = &field.member else {
                return Err(syn::Error::new_spanned(
                    field,
                    "expected a named table field",
                ));
            };
            tables.push(Table {
                field: name.clone(),
                handle: None,
            });
        }
        Expr::Index(index) => {
            table_path(&index.expr, tables)?;
            let Expr::Field(field) = &*index.index else {
                return Err(syn::Error::new_spanned(
                    &index.index,
                    "expected `args.handle`",
                ));
            };
            let Expr::Path(base) = &*field.base else {
                return Err(syn::Error::new_spanned(
                    &index.index,
                    "expected `args.handle`",
                ));
            };
            let Member::Named(handle) = &field.member else {
                return Err(syn::Error::new_spanned(
                    &index.index,
                    "expected `args.handle`",
                ));
            };
            if !base.path.is_ident("args") || tables.last().unwrap().handle.is_some() {
                return Err(syn::Error::new_spanned(
                    &index.index,
                    "expected `args.handle`",
                ));
            }
            tables.last_mut().unwrap().handle = Some(handle.clone());
        }
        _ => {
            return Err(syn::Error::new_spanned(
                expr,
                "expected a table path such as `vms` or `vms[args.vm_id].channels`",
            ))
        }
    }
    Ok(())
}

fn configuration(attrs: &[Attribute]) -> Vec<&Attribute> {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
        .collect()
}

#[derive(Clone, Copy)]
enum Operation {
    Create,
    Access,
}

fn operation(method: &mut ImplItemFn) -> Result<Option<Operation>> {
    let mut operation = None;
    for attr in core::mem::take(&mut method.attrs) {
        let path = attr.path();
        let mut segments = path.segments.iter().rev();
        let name = segments.next().map(|segment| &segment.ident);
        let namespace = segments.next().map(|segment| &segment.ident);
        let kind = if namespace.is_some_and(|name| name == "ioctl") {
            match name.map(Ident::to_string).as_deref() {
                Some("create") => Some(Operation::Create),
                Some("access") => Some(Operation::Access),
                _ => None,
            }
        } else {
            None
        };
        if let Some(kind) = kind {
            if operation.is_some() || !matches!(attr.meta, Meta::Path(_)) {
                return Err(syn::Error::new_spanned(
                    attr,
                    "expected one ioctl method marker",
                ));
            }
            operation = Some(kind);
        } else {
            method.attrs.push(attr);
        }
    }
    Ok(operation)
}

fn receiver(method: &ImplItemFn) -> Result<bool> {
    let Some(FnArg::Receiver(receiver)) = method.sig.inputs.first() else {
        return Err(syn::Error::new_spanned(
            &method.sig,
            "expected `&self` or `self: Pin<&Self>`",
        ));
    };
    if receiver.reference.is_some() && receiver.mutability.is_none() {
        return Ok(false);
    }
    if let Type::Path(path) = &*receiver.ty {
        if let Some(segment) = path.path.segments.last() {
            if segment.ident == "Pin" {
                if let PathArguments::AngleBracketed(args) = &segment.arguments {
                    if let Some(GenericArgument::Type(Type::Reference(reference))) =
                        args.args.first()
                    {
                        if args.args.len() == 1 && reference.mutability.is_none() {
                            if let Type::Path(ty) = &*reference.elem {
                                if ty.path.is_ident("Self") {
                                    return Ok(true);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Err(syn::Error::new_spanned(
        receiver,
        "expected `&self` or `self: Pin<&Self>`",
    ))
}

fn request(method: &ImplItemFn) -> Result<&Type> {
    let sig = &method.sig;
    if sig.asyncness.is_some()
        || sig.unsafety.is_some()
        || sig.constness.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
        || !sig.generics.params.is_empty()
        || sig.generics.where_clause.is_some()
    {
        return Err(syn::Error::new_spanned(
            sig,
            "expected a safe, non-generic ioctl method",
        ));
    }
    if !(2..=3).contains(&sig.inputs.len()) {
        return Err(syn::Error::new_spanned(
            sig,
            "expected parent or receiver, request, and optionally a DRM file",
        ));
    }
    let Some(FnArg::Typed(arg)) = sig.inputs.iter().nth(1) else {
        return Err(syn::Error::new_spanned(sig, "expected a request reference"));
    };
    let Type::Reference(reference) = &*arg.ty else {
        return Err(syn::Error::new_spanned(arg, "expected a request reference"));
    };
    Ok(&reference.elem)
}

fn route(tables: &[Table], ids: &[TokenStream], body: TokenStream) -> TokenStream {
    let mut body = body;
    for (depth, table) in tables[..tables.len() - 1].iter().enumerate().rev() {
        let field = &table.field;
        let id = &ids[depth];
        let parent = format_ident!("__ioctl_parent_{depth}");
        body = quote! {
            let #parent = __ioctl_objects.#field.get(#id)
                .ok_or(::kernel::error::code::ENOENT)?;
            #parent.with_objects(|__ioctl_objects| { #body })
        };
    }
    quote! {
        __ioctl_file.inner_with(|__ioctl_private| {
            __ioctl_private.with_objects(|__ioctl_objects| { #body })
        })
    }
}

pub(crate) fn expand(args: TokenStream, mut input: ItemImpl) -> Result<TokenStream> {
    if input.trait_.is_some() || input.unsafety.is_some() {
        return Err(syn::Error::new_spanned(
            &input,
            "expected an inherent implementation",
        ));
    }
    let mut driver: Option<Type> = None;
    let mut table: Option<Expr> = None;
    let mut handle: Option<Ident> = None;
    syn::meta::parser(|meta| {
        if meta.path.is_ident("driver") && driver.is_none() {
            driver = Some(meta.value()?.parse()?);
        } else if meta.path.is_ident("table") && table.is_none() {
            table = Some(meta.value()?.parse()?);
        } else if meta.path.is_ident("handle") && handle.is_none() {
            handle = Some(meta.value()?.parse()?);
        } else {
            return Err(meta.error("expected unique `driver`, `table`, and `handle` options"));
        }
        Ok(())
    })
    .parse2(args)?;
    let missing = || syn::Error::new(input.span(), "expected `driver`, `table`, and `handle`");
    let driver = driver.ok_or_else(missing)?;
    let table = table.ok_or_else(missing)?;
    let handle = handle.ok_or_else(missing)?;
    let mut tables = Vec::new();
    table_path(&table, &mut tables)?;
    if tables.last().unwrap().handle.is_some() {
        return Err(syn::Error::new_spanned(
            table,
            "the target table must not be indexed",
        ));
    }

    let Type::Path(path) = &*input.self_ty else {
        return Err(syn::Error::new_spanned(
            &input.self_ty,
            "expected an object type path",
        ));
    };
    let name = path.path.segments.last().unwrap().ident.clone();
    let template = format_ident!("__drm_ioctl_handlers_{name}", span = Span::mixed_site());
    let mut object = input.self_ty.clone();
    struct EraseLifetimes;
    impl VisitMut for EraseLifetimes {
        fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
            if lifetime.ident != "static" {
                *lifetime = syn::Lifetime::new("'_", lifetime.span());
            }
        }
    }
    EraseLifetimes.visit_type_mut(&mut object);

    let target = &tables.last().unwrap().field;
    let ancestors: Vec<_> = tables[..tables.len() - 1]
        .iter()
        .map(|table| table.handle.as_ref().unwrap())
        .collect();
    let ancestor_ids: Vec<_> = ancestors
        .iter()
        .map(|field| quote!(__ioctl_args.#field))
        .collect();
    let table_binding = quote! {
        let __ioctl_table: &::kernel::drm::ioctl::ObjectTable<#object> =
            &__ioctl_objects.#target;
    };
    let context = quote! {
        _dev: &::kernel::drm::Device<#driver, ::kernel::drm::Registered>,
        _reg: &<#driver as ::kernel::drm::Driver>::RegistrationData<'_>,
    };
    let mut wrappers = Vec::new();
    let mut methods = Vec::new();
    let mut has_create = false;
    for item in &mut input.items {
        let ImplItem::Fn(method) = item else {
            continue;
        };
        let Some(operation) = operation(method)? else {
            continue;
        };
        let request = request(method)?;
        let method_name = &method.sig.ident;
        if method_name == "drop" {
            return Err(syn::Error::new_spanned(
                method_name,
                "`drop` is reserved for automatic object destruction",
            ));
        }
        let wrapper = format_ident!("__ioctl_{method_name}");
        let extra = (method.sig.inputs.len() == 3).then(|| quote!(, __ioctl_file));
        let body = match operation {
            Operation::Create => {
                if has_create || matches!(method.sig.inputs.first(), Some(FnArg::Receiver(_))) {
                    return Err(syn::Error::new_spanned(
                        method,
                        "expected one constructor without a receiver",
                    ));
                }
                has_create = true;
                quote! {
                    #table_binding
                    __ioctl_args.#handle = __ioctl_table.insert(
                        <#object>::#method_name(__ioctl_objects.parent(), __ioctl_args #extra),
                        ::kernel::alloc::flags::GFP_KERNEL,
                    )?;
                    Ok(0)
                }
            }
            Operation::Access => {
                let receiver = if receiver(method)? {
                    quote!(__ioctl_object.as_pin())
                } else {
                    quote!(__ioctl_object.as_pin().get_ref())
                };
                quote! {
                    #table_binding
                    let __ioctl_object = __ioctl_table.get(__ioctl_args.#handle)
                        .ok_or(::kernel::error::code::ENOENT)?;
                    <#object>::#method_name(#receiver, __ioctl_args #extra)
                }
            }
        };
        let body = route(&tables, &ancestor_ids, body);
        let cfg = configuration(&method.attrs);
        methods.push(quote! {
            (@method $object:path, #method_name, $request:ty) => {{
                use $object as __IoctlObject;
                __IoctlObject::#wrapper
            }};
        });
        wrappers.push(quote! {
            #(#cfg)*
            #[doc(hidden)]
            pub(crate) fn #wrapper(
                #context
                __ioctl_args: &mut #request,
                __ioctl_file: &::kernel::drm::File<#driver>,
            ) -> ::kernel::error::Result<u32> {
                #body
            }
        });
    }

    let count = tables.len();
    let last = count - 1;
    let ids: Vec<_> = (0..last).map(|index| quote!(__ioctl_ids[#index])).collect();
    let destroy = route(
        &tables,
        &ids,
        quote! {
            #table_binding
            __ioctl_table.remove(__ioctl_ids[#last])?;
            Ok(0)
        },
    );
    wrappers.push(quote! {
        #[doc(hidden)]
        pub(crate) fn __ioctl_destroy(
            #context
            __ioctl_ids: [u32; #count],
            __ioctl_file: &::kernel::drm::File<#driver>,
        ) -> ::kernel::error::Result<u32> {
            #destroy
        }
    });
    input
        .items
        .extend(wrappers.into_iter().map(ImplItem::Verbatim));
    let cfg = configuration(&input.attrs);

    Ok(quote! {
        #input

        #(#cfg)*
        #[doc(hidden)]
        macro_rules! #template {
            (@method $object:path, drop, $request:ty) => {{
                use $object as __IoctlObject;
                |dev: &_, reg: &_, args: &mut $request, file: &_| {
                    __IoctlObject::__ioctl_destroy(
                        dev, reg, [#(args.#ancestors,)* args.#handle], file,
                    )
                }
            }};
            #(#methods)*
            (@method $object:path, $method:ident, $request:ty) => {{
                use $object as __IoctlObject;
                __IoctlObject::$method
            }};
        }
        #(#cfg)*
        #[doc(hidden)]
        pub(crate) use #template as #name;
    })
}
