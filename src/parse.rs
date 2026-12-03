use std::collections::HashMap;

use quote::ToTokens as _;
use syn::{
    Attribute, Expr, Ident, Lit, Meta, MetaList, MetaNameValue, NestedMeta,
    Path, Type, parse::Parse,
};

use crate::{
    AttrType, ContainerAttrs, ConvertType, FieldAttrs, FieldOp, ForeignAction,
    ForeignFields, KeyValue, MaybeFromAttrs, MemberLike, Ownership, TypeTag,
    Types,
};

impl<M: MemberLike> ContainerAttrs<M> {
    pub(crate) fn parse(attrs: &[Attribute]) -> Result<Self, ParseAttrsError> {
        let attrs = Self {
            from: parse_try_from_attrs(attrs, "from", false)?,
            from_self: parse_try_from_attrs(attrs, "from_self", true)?,
            try_from: parse_try_from_attrs(attrs, "try_from", false)?,
            try_from_self: parse_try_from_attrs(attrs, "try_from_self", true)?,
        };
        if attrs.is_empty() {
            Err(ParseAttrsError::NothingToImplement)
        } else {
            Ok(attrs)
        }
    }
}

#[derive(Debug)]
#[expect(dead_code)]
pub(crate) enum ParseAttrsError {
    UnsupportedStructure,
    ParseMeta,
    NoPaths,
    DuplicateAttributes,
    ConflictingAttributes,
    NoErrType,
    UnnecessaryErrType,
    UnsupportedErrLiteral(LitParseError),
    UnsupportedKeyLiteral(LitParseError),
    UnsupportedType(LitParseError),
    UnsupportedExpressionLiteral(LitParseError),
    NothingToImplement,
    UnsupportedNameValue { name: String, value: String },
    UnsupportedPath,
    CantRename,
}

impl ParseAttrsError {
    pub(crate) fn unsupported_name_value(
        name: impl Into<String>,
        value: Expr,
    ) -> Self {
        Self::UnsupportedNameValue {
            name: name.into(),
            value: value.to_token_stream().to_string(),
        }
    }
}

fn parse_try_from_attrs<T, M: MemberLike>(
    attrs: &[Attribute],
    filter_path: &str,
    from_self: bool,
) -> Result<Option<T>, ParseAttrsError>
where
    MaybeFromAttrs<M>: TryInto<T, Error = ParseAttrsError>,
{
    let mut types = HashMap::<TypeTag, AttrType<M>>::new();
    let mut err_ty = None;
    let iter = attrs
        .iter()
        .filter(|attr| path_eq_convert(&attr.path, filter_path));

    let mut attr_is_missing = true;

    for attr in iter {
        attr_is_missing = false;
        let meta = attr.parse_meta().map_err(|_| ParseAttrsError::ParseMeta)?;
        match meta {
            Meta::List(list) => {
                for nested in list.nested {
                    match nested {
                        NestedMeta::Meta(nested_meta) => match nested_meta {
                            Meta::NameValue(name_value)
                                if path_eq(&name_value.path, "Error") =>
                            {
                                let err: Type = lit_parse(&name_value.lit)
                                    .map_err(
                                        ParseAttrsError::UnsupportedErrLiteral,
                                    )?;
                                if let Some(_old_err) = err_ty.replace(err) {
                                    return Err(
                                        ParseAttrsError::DuplicateAttributes,
                                    );
                                }
                            }
                            Meta::NameValue(name_value) => {
                                let key = name_value
                                    .path
                                    .get_ident()
                                    .cloned()
                                    .ok_or(
                                        ParseAttrsError::UnsupportedStructure,
                                    )?;
                                let map = ConvertType::parse(&name_value.lit)?;
                                if let Some(_old_value) = types.insert(
                                    TypeTag(key),
                                    AttrType {
                                        ty: map,
                                        extra_foreign_fields: Default::default(
                                        ),
                                    },
                                ) {
                                    return Err(
                                        ParseAttrsError::DuplicateAttributes,
                                    );
                                }
                            }
                            Meta::List(list) => {
                                let key =
                                    list.path.get_ident().cloned().ok_or(
                                        ParseAttrsError::UnsupportedStructure,
                                    )?;
                                let mut map: Option<ConvertType> = None;
                                let mut extra_foreign_fields =
                                    ForeignFields::default();
                                for meta in list.nested {
                                    match meta {
                                        NestedMeta::Lit(lit) => {
                                            if map.replace(ConvertType::parse(&lit)?).is_some() {
                                                return Err(ParseAttrsError::DuplicateAttributes);
                                            }
                                        }
                                        NestedMeta::Meta(meta) => {
                                            match meta {
                                                Meta::List(list) if path_eq(&list.path, "ignore") => {
                                                    if from_self {
                                                        return Err(ParseAttrsError::UnsupportedStructure);
                                                    }
                                                    for nested in list.nested {
                                                        match nested {
                                                            NestedMeta::Lit(lit) => {
                                                                let field: M = lit_parse(&lit)
                                                                    .map_err(ParseAttrsError::UnsupportedKeyLiteral)?;
                                                                extra_foreign_fields.insert(field, ForeignAction::Ignored)?;
                                                            }
                                                            _ => return Err(ParseAttrsError::UnsupportedStructure),
                                                        }
                                                    }
                                                }
                                                Meta::List(list) if path_eq(&list.path, "default") => {
                                                    if !from_self {
                                                        return Err(ParseAttrsError::UnsupportedStructure);
                                                    }
                                                    for nested in list.nested {
                                                        match nested {
                                                            NestedMeta::Lit(lit) => {
                                                                let field: M = lit_parse(&lit)
                                                                    .map_err(ParseAttrsError::UnsupportedKeyLiteral)?;
                                                                extra_foreign_fields.insert(field, ForeignAction::Default)?;
                                                            }
                                                            _ => return Err(ParseAttrsError::UnsupportedStructure),
                                                        }
                                                    }
                                                }
                                                _ => return Err(ParseAttrsError::UnsupportedStructure),
                                            }
                                        }
                                    }
                                }
                                match map {
                                    None => {
                                        return Err(ParseAttrsError::UnsupportedStructure);
                                    }
                                    Some(map) => {
                                        if let Some(_old_value) = types.insert(
                                            TypeTag(key),
                                            AttrType {
                                                ty: map,
                                                extra_foreign_fields,
                                            },
                                        ) {
                                            return Err(ParseAttrsError::DuplicateAttributes);
                                        }
                                    }
                                }
                            }
                            _ => {
                                return Err(
                                    ParseAttrsError::UnsupportedStructure,
                                );
                            }
                        },
                        _ => return Err(ParseAttrsError::UnsupportedStructure),
                    }
                }
            }
            _ => return Err(ParseAttrsError::UnsupportedStructure),
        }
    }
    if attr_is_missing {
        return Ok(None);
    }
    if types.is_empty() {
        return Err(ParseAttrsError::NoPaths);
    }
    Ok(Some(
        MaybeFromAttrs {
            err_ty,
            types: Types(types),
        }
        .try_into()?,
    ))
}

impl<FO: FieldOp> FieldAttrs<FO> {
    pub(crate) fn parse(
        attrs: &[Attribute],
        filter_path: &str,
    ) -> Result<Self, ParseAttrsError> {
        let mut map = HashMap::new();
        let mut with = None::<FO>;
        let mut with_rename = None;
        let iter = attrs
            .iter()
            .filter(|attr| path_eq_convert(&attr.path, filter_path));

        for attr in iter {
            let meta =
                attr.parse_meta().map_err(|_| ParseAttrsError::ParseMeta)?;
            match meta {
                Meta::List(list) => {
                    for nested in list.nested {
                        match nested {
                            NestedMeta::Meta(nested_meta) => {
                                match nested_meta {
                                    Meta::NameValue(name_value) => {
                                        if let Some(_old_with) = with.replace(
                                            map_from_name_value(&name_value)?,
                                        ) {
                                            return Err(ParseAttrsError::DuplicateAttributes);
                                        }
                                    }
                                    Meta::Path(path) => {
                                        if let Some(_old_with) =
                                            with.replace(map_from_path(&path)?)
                                        {
                                            return Err(ParseAttrsError::DuplicateAttributes);
                                        }
                                    }
                                    Meta::List(list) => {
                                        if let Some(key) =
                                            list.path.get_ident().cloned()
                                        {
                                            if &key == "rename" {
                                                let ident =
                                                    single_lit_from_meta_list(
                                                        &list,
                                                    )?;
                                                if let Some(_old_rename) =
                                                    with_rename.replace(ident)
                                                {
                                                    return Err(ParseAttrsError::DuplicateAttributes);
                                                }
                                            } else {
                                                let with =
                                                    map_from_meta_list(&list)?;
                                                if let Some(_old_value) = map
                                                    .insert(TypeTag(key), with)
                                                {
                                                    return Err(ParseAttrsError::DuplicateAttributes);
                                                }
                                            }
                                        } else {
                                            return Err(ParseAttrsError::UnsupportedStructure);
                                        }
                                    }
                                }
                            }
                            _ => {
                                return Err(
                                    ParseAttrsError::UnsupportedStructure,
                                );
                            }
                        }
                    }
                }
                _ => return Err(ParseAttrsError::UnsupportedStructure),
            }
        }
        Ok(Self {
            map,
            with: with.unwrap_or_default().rename(with_rename)?,
        })
    }
}

fn map_from_meta_list<FO: FieldOp>(
    meta_list: &MetaList,
) -> Result<FO, ParseAttrsError> {
    let mut map = None::<FO>;
    let mut rename = None;
    for nested in &meta_list.nested {
        match nested {
            NestedMeta::Meta(meta) => match kv_from_meta(meta)? {
                KeyValue::Map(value) => {
                    if let Some(_old_value) = map.replace(value) {
                        return Err(ParseAttrsError::UnsupportedStructure);
                    }
                }
                KeyValue::Rename(value) => {
                    if let Some(_old_value) = rename.replace(value) {
                        return Err(ParseAttrsError::DuplicateAttributes);
                    }
                }
            },
            _ => return Err(ParseAttrsError::UnsupportedStructure),
        }
    }
    map.unwrap_or_default().rename(rename)
}

fn map_from_name_value<FO: FieldOp>(
    name_value: &MetaNameValue,
) -> Result<FO, ParseAttrsError> {
    let ident = name_value
        .path
        .get_ident()
        .ok_or(ParseAttrsError::UnsupportedStructure)?;
    let expr: Expr = lit_parse(&name_value.lit)
        .map_err(ParseAttrsError::UnsupportedExpressionLiteral)?;
    let key = ident.to_string();
    FO::from_key_expr(&key, expr)
}

fn map_from_path<FO: FieldOp>(path: &Path) -> Result<FO, ParseAttrsError> {
    let ident = path
        .get_ident()
        .ok_or(ParseAttrsError::UnsupportedStructure)?;
    let key = ident.to_string();
    FO::from_key(&key)
}

fn kv_from_meta<FO: FieldOp>(
    meta: &Meta,
) -> Result<KeyValue<FO>, ParseAttrsError> {
    Ok(KeyValue::Map(match meta {
        Meta::NameValue(name_value) => map_from_name_value(name_value)?,
        Meta::Path(path) => map_from_path(path)?,
        Meta::List(list) => {
            if let Some(key) = list.path.get_ident().cloned() {
                if &key == "rename" {
                    let member = single_lit_from_meta_list(list)?;
                    return Ok(KeyValue::Rename(member));
                }
            }
            return Err(ParseAttrsError::UnsupportedStructure);
        }
    }))
}

fn ident_from_meta(meta: &Meta) -> Result<&Ident, ParseAttrsError> {
    match meta {
        Meta::Path(path) => path
            .get_ident()
            .ok_or(ParseAttrsError::UnsupportedStructure),
        _ => Err(ParseAttrsError::UnsupportedStructure),
    }
}

fn path_eq(path: &Path, str: &str) -> bool {
    path.get_ident()
        .map(|ident| ident == str)
        .unwrap_or_default()
}

fn path_eq_convert(path: &Path, str: &str) -> bool {
    path_eq(path, str)
    /*
    let mut iter = path.segments.iter();
    matches!(
        iter.next(),
        Some(convert) if convert.arguments.is_none() && &convert.ident == "convert"
    )
    && matches!(
        (iter.next(), iter.next()),
        (Some(segment), None) if segment.arguments.is_none() && &segment.ident == str
    )
    */
}

fn _single_meta_from_meta_list(
    meta_list: &MetaList,
) -> Result<&Meta, ParseAttrsError> {
    if meta_list.nested.len() != 1 {
        return Err(ParseAttrsError::UnsupportedStructure);
    }
    let nested_meta = meta_list.nested.iter().next().unwrap();
    match nested_meta {
        NestedMeta::Meta(nested_meta) => Ok(nested_meta),
        _ => Err(ParseAttrsError::UnsupportedStructure),
    }
}

fn single_lit_from_meta_list<T: Parse + From<Ident>>(
    meta_list: &MetaList,
) -> Result<T, ParseAttrsError> {
    if meta_list.nested.len() != 1 {
        return Err(ParseAttrsError::UnsupportedStructure);
    }
    let nested_meta = meta_list.nested.iter().next().unwrap();
    Ok(match nested_meta {
        NestedMeta::Meta(nested_meta) => {
            ident_from_meta(nested_meta)?.clone().into()
        }
        NestedMeta::Lit(lit) => lit_parse(lit)
            .ok()
            .ok_or(ParseAttrsError::UnsupportedStructure)?,
    })
}

#[derive(Debug)]
#[expect(dead_code)]
pub(crate) struct LitParseError(String);

impl From<&Lit> for LitParseError {
    fn from(lit: &Lit) -> Self {
        Self(lit.to_token_stream().to_string())
    }
}

fn lit_parse<T: Parse>(lit: &Lit) -> Result<T, LitParseError> {
    if let Lit::Str(lit_str) = lit {
        lit_str.parse().ok()
    } else {
        None
    }
    .ok_or_else(|| lit.into())
}

impl ConvertType {
    fn parse(lit: &Lit) -> Result<Self, ParseAttrsError> {
        let ty: Type =
            lit_parse(lit).map_err(ParseAttrsError::UnsupportedType)?;
        match ty {
            Type::Path(path) => return Ok(path.into()),
            Type::Reference(ty) => {
                let ownership = if ty.mutability.is_some() {
                    Ownership::Mut
                } else {
                    Ownership::Ref
                };
                if let Type::Path(path) = *ty.elem {
                    return Ok(Self { path, ownership });
                }
            }
            _ => (),
        }
        Err(ParseAttrsError::UnsupportedType(lit.into()))
    }
}
