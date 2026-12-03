mod from;
mod try_from;

use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{DataEnum, Ident, Member, TypePath};

use crate::{
    ContainerAttrs, ConvertType, FieldAttrs, FieldMapping, FieldNamer, FieldOp,
    Subject, TypeRef, Types, convert_struct::AllFieldsOptions,
    parse_field_attrs,
};

type VariantName = Ident;

pub(super) fn derive_convert_enum(
    ContainerAttrs {
        from,
        from_self,
        try_from,
        try_from_self,
    }: &ContainerAttrs<VariantName>,
    subject: &Subject,
    data: &DataEnum,
) -> TokenStream2 {
    let subject = ConvertType::from(subject.clone());
    [
        from.as_ref()
            .map(|attrs| from::derive_from_enum(attrs, &subject, data, false)),
        from_self
            .as_ref()
            .map(|attrs| from::derive_from_enum(attrs, &subject, data, true)),
        try_from.as_ref().map(|attrs| {
            try_from::derive_try_from_enum(attrs, &subject, data, false)
        }),
        try_from_self.as_ref().map(|attrs| {
            try_from::derive_try_from_enum(attrs, &subject, data, true)
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

struct OneVariantOptions<'a, FO: FieldOp> {
    name: &'a VariantName,
    context: FO::FieldContext,
    attrs: FieldAttrs<FO>,
}

struct VariantContext<FieldsOps> {
    fields: Option<AllFieldsOptions<FieldsOps>>,
}

struct AllVariantsOptions<'a, FO: FieldOp> {
    variants: Vec<OneVariantOptions<'a, FO>>,
}

impl<
    'a,
    FO: FieldOp<FieldContext = VariantContext<FieldsOps>, Member = VariantName>,
    FieldsOps: FieldOp<FieldContext = (), Member = Member>,
> AllVariantsOptions<'a, FO>
{
    fn parse(
        data: &'a DataEnum,
        filter_path: &str,
        types: &Types<FO::Member>,
    ) -> Self {
        let variants = &data.variants;
        let variants = variants
            .into_iter()
            .map(|variant| {
                let fields = if variant.fields.is_empty() {
                    None
                } else {
                    Some(AllFieldsOptions::<FieldsOps>::parse(
                        &variant.fields,
                        filter_path,
                        &Types(Default::default()),
                    ))
                };
                let attrs = parse_field_attrs(&variant.attrs, filter_path)
                    .expect("Parse attributes to find field options");
                attrs.check(types);
                OneVariantOptions {
                    name: &variant.ident,
                    context: VariantContext { fields },
                    attrs,
                }
            })
            .collect();
        Self { variants }
    }

    fn lines_n_fields(
        &self,
        from_self: bool,
        type_ref @ TypeRef {
            key,
            extra_foreign_fields,
            ..
        }: TypeRef<FO::Member, TypePath>,
    ) -> TokenStream2 {
        let mut foreign_fields = extra_foreign_fields.clone();
        let lines = self.variants.iter().filter_map(|field| {
            let name = field.name;
            let mut namer = FieldNamer {
                from_self,
                name,
                foreign_fields: &mut foreign_fields,
                type_ref,
                context: &field.context,
            };
            let res = field.attrs.map_for(key).quote(&mut namer);
            res
        });
        //let defaults = foreign_fields.defaults().map(|member| )
        let lines = quote!(
            #(
                #lines,
            )*
        );
        lines
    }
}

fn enum_variant(ty: &TypePath, variant: VariantName) -> TypePath {
    let mut ty = ty.clone();
    ty.path.segments.push(variant.into());
    ty
}

fn quote_into<
    'a,
    FO: FieldOp<FieldContext = VariantContext<FO2>, Member = Ident>,
    FO2: FieldOp<FieldContext = (), Member = Member>,
>(
    namer @ &mut FieldNamer {
        from_self,
        type_ref: TypeRef { key, from, to, .. },
        context,
        ..
    }: &mut FieldNamer<'a, FO>,
    rename: &'a Option<Ident>,
) -> TokenStream2 {
    let fields = &context.fields;
    let FieldMapping { this, other } = namer.with(rename);

    let from = &enum_variant(from, other);
    let to = &enum_variant(to, this);

    if let Some(fields) = fields {
        fields.lines_n_fields(
            from_self,
            TypeRef {
                key,
                from,
                to,
                extra_foreign_fields: &Default::default(),
            },
        )
    } else {
        quote!(#from => #to)
    }
}

fn quote_default<
    'a,
    FO: FieldOp<FieldContext = VariantContext<FO2>, Member = Ident>,
    FO2,
>(
    namer @ &mut FieldNamer {
        name,
        type_ref: TypeRef { from, to, .. },
        context,
        ..
    }: &mut FieldNamer<'a, FO>,
) -> TokenStream2 {
    let fields = &context.fields;
    let _ = namer.with(None);

    if fields.is_some() {
        quote!(#from::#name{..} => #to::default(),)
    } else {
        quote!(#from::#name => #to::default(),)
    }
}
