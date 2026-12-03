use proc_macro2::{Ident, TokenStream as TokenStream2};
use quote::quote;
use syn::{DataStruct, Fields, Member, spanned::Spanned};

use crate::{
    ContainerAttrs, ConvertType, FieldAttrs, FieldNamer, FieldOp, Subject,
    TypeRef, Types, parse_field_attrs,
};

pub(super) mod from;
pub(super) mod try_from;

pub(super) fn derive_convert_struct(
    ContainerAttrs {
        from,
        from_self,
        try_from,
        try_from_self,
    }: &ContainerAttrs<Member>,
    subject: &Subject,
    data: &DataStruct,
) -> TokenStream2 {
    let subject = ConvertType::from(subject.clone());
    [
        from.as_ref().map(|attrs| {
            from::derive_from_struct(attrs, &subject, data, false)
        }),
        from_self
            .as_ref()
            .map(|attrs| from::derive_from_struct(attrs, &subject, data, true)),
        try_from.as_ref().map(|attrs| {
            try_from::derive_try_from_struct(attrs, &subject, data, false)
        }),
        try_from_self.as_ref().map(|attrs| {
            try_from::derive_try_from_struct(attrs, &subject, data, true)
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

struct OneFieldOptions<FO> {
    name: Member,
    attrs: FieldAttrs<FO>,
}

pub(crate) struct AllFieldsOptions<FO> {
    fields: Vec<OneFieldOptions<FO>>,
}

impl<FO: FieldOp<FieldContext = (), Member = Member>> AllFieldsOptions<FO> {
    pub(crate) fn parse(
        fields: &Fields,
        filter_path: &str,
        types: &Types<FO::Member>,
    ) -> Self {
        let fields = match fields {
            Fields::Named(fields) => &fields.named,
            Fields::Unnamed(fields) => &fields.unnamed,
            _ => unimplemented!("Unit structs are unsupported"),
        };
        let fields = fields
            .into_iter()
            .enumerate()
            .map(|(i, field)| {
                let attrs = parse_field_attrs(&field.attrs, filter_path)
                    .expect("Parse attributes to find field options");
                attrs.check(types);
                OneFieldOptions {
                    name: field.ident.clone().map_or_else(
                        || Member::Unnamed(i.into()),
                        Member::Named,
                    ),
                    attrs,
                }
            })
            .collect();
        AllFieldsOptions { fields }
    }

    pub(crate) fn len(&self) -> usize {
        self.fields.len()
    }

    pub(crate) fn lines_n_fields(
        &self,
        from_self: bool,
        type_ref @ TypeRef {
            key,
            from,
            to,
            extra_foreign_fields,
        }: TypeRef<FO::Member>,
    ) -> TokenStream2 {
        let mut foreign_fields = extra_foreign_fields.clone();
        let lines = self.fields.iter().filter_map(|field| {
            let name: &Member = &field.name;
            let mut namer = FieldNamer {
                from_self,
                name,
                foreign_fields: &mut foreign_fields,
                type_ref,
                context: &(),
            };
            field.attrs.map_for(key).quote(&mut namer)
        });
        let lines = quote!(
            #(
                #lines,
            )*
        );
        let extra_lines = foreign_fields
            .defaults()
            .map(|name| quote!(#name: Default::default()));
        let enumerables = foreign_fields.enumerables();
        let bindings = enumerables
            .clone()
            .enumerate()
            .map(|(index, member)| FO::make_alias(index, member.clone()));
        let ignoreds = foreign_fields.ignoreds();
        let lines = quote!(
            #from {
                #(
                    #enumerables: #bindings,
                )*
                #(
                    #ignoreds: _,
                )*
            } => #to {
                #lines
                #(
                    #extra_lines,
                )*
            }
        );
        lines
    }
}

fn make_alias(index: usize, member: Member) -> Member {
    let span = member.span();
    Member::Named(Ident::new(&format!("__val{index}"), span))
}
