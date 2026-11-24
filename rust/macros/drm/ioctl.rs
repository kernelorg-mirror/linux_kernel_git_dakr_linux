// SPDX-License-Identifier: GPL-2.0

pub(crate) mod handlers;

use proc_macro2::{
    Span,
    TokenStream, //
};
use quote::quote;
use syn::{
    parse_quote,
    visit::Visit,
    visit_mut::VisitMut,
    Data,
    DeriveInput,
    Fields,
    Lifetime,
    Result,
    Type, //
};

fn parent_lifetime(input: &DeriveInput, domain: Option<&Type>) -> Lifetime {
    #[derive(Default)]
    struct Lifetimes(Vec<String>);

    impl<'ast> Visit<'ast> for Lifetimes {
        fn visit_lifetime(&mut self, lifetime: &'ast Lifetime) {
            self.0.push(lifetime.ident.to_string());
        }
    }

    let mut lifetimes = Lifetimes::default();
    lifetimes.visit_generics(&input.generics);
    if let Some(domain) = domain {
        lifetimes.visit_type(domain);
    }

    let mut name = "__ioctl".to_owned();
    while lifetimes.0.contains(&name) {
        name.push('_');
    }
    Lifetime::new(&format!("'{name}"), Span::mixed_site())
}

pub(crate) fn derive_type(input: DeriveInput) -> Result<TokenStream> {
    let mut domain: Option<Type> = None;
    for attr in &input.attrs {
        if !attr.path().is_ident("ioctl") {
            continue;
        }

        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("domain") {
                return Err(meta.error("expected `domain = DomainType<'_, ...>`"));
            }
            if domain.is_some() {
                return Err(meta.error("duplicate ioctl domain"));
            }
            domain = Some(meta.value()?.parse()?);
            Ok(())
        })?;
    }

    let lifetime = parent_lifetime(&input, domain.as_ref());
    let has_domain = domain.is_some();
    let (domain, init) = if let Some(mut domain) = domain {
        struct ParentLifetime<'a>(&'a Lifetime);

        impl VisitMut for ParentLifetime<'_> {
            fn visit_lifetime_mut(&mut self, lifetime: &mut Lifetime) {
                if lifetime.ident == "_" {
                    *lifetime = self.0.clone();
                }
            }
        }

        ParentLifetime(&lifetime).visit_type_mut(&mut domain);
        (quote!(#domain), quote!(<Self::Objects<#lifetime>>::new()))
    } else {
        (
            quote!(()),
            quote!(::core::result::Result::<(), ::kernel::error::Error>::Ok(())),
        )
    };

    let ident = input.ident;
    let mut generics = input.generics;
    generics
        .make_where_clause()
        .predicates
        .push(parse_quote!(Self: ::core::marker::Sized));
    // For child domains, let auto-trait checking use the fields. A bound on `Self` can force
    // shortened parent borrows to use the outer lifetimes instead.
    if !has_domain {
        generics.make_where_clause().predicates.push(parse_quote!(
            Self: ::core::marker::Send + ::core::marker::Sync
        ));
    }
    let (impl_generics, type_generics, where_clause) = generics.split_for_impl();

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics ::kernel::drm::ioctl::Type for #ident #type_generics #where_clause {
            type Objects<#lifetime> = #domain where Self: #lifetime;

            fn new<#lifetime>(
                _: ::core::pin::Pin<&#lifetime Self>,
            ) -> impl ::kernel::prelude::PinInit<
                Self::Objects<#lifetime>,
                ::kernel::error::Error,
            > {
                #init
            }
        }
    })
}

pub(crate) fn derive_domain(input: DeriveInput) -> Result<TokenStream> {
    let fields = match &input.data {
        Data::Struct(syn::DataStruct {
            fields: Fields::Named(fields),
            ..
        }) => &fields.named,
        _ => {
            return Err(syn::Error::new_spanned(
                &input,
                "expected a named-field struct",
            ))
        }
    };
    let initializers = fields.iter().map(|field| {
        let name = &field.ident;
        let ty = &field.ty;
        quote!(#name <- <#ty>::new())
    });
    let ident = &input.ident;
    let visibility = &input.vis;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #ident #type_generics #where_clause {
            /// Creates an empty ioctl domain.
            #visibility fn new() -> impl ::kernel::prelude::PinInit<Self, ::kernel::error::Error> {
                ::kernel::try_pin_init!(Self {
                    #(#initializers,)*
                })
            }
        }
    })
}
