use compiler::analysis::TypeTerm;
use compiler::loader::{DeclarationId, DeclarationKind, DeclarationOrdinal, Origin};
use std::cmp::Ordering;
use std::fmt;
use std::ops::Deref;

#[derive(Clone, Debug)]
pub(crate) struct Declared(pub DeclarationId);

impl Deref for Declared {
    type Target = DeclarationId;

    fn deref(&self) -> &DeclarationId {
        &self.0
    }
}

impl PartialEq for Declared {
    fn eq(&self, other: &Self) -> bool {
        self.0.ordinal == other.0.ordinal
    }
}

impl Eq for Declared {}

impl PartialOrd for Declared {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Declared {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.ordinal.cmp(&other.0.ordinal)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Type {
    Primitive(&'static str),
    Reference {
        mutable: bool,
        referent: Box<Type>,
    },
    Nominal {
        declaration: Declared,
        arguments: Vec<Type>,
    },
    Tuple(Vec<Type>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    pub offset: u64,
    pub ty: Type,
    pub declaration: Option<DeclarationOrdinal>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Variant {
    pub declaration: DeclarationOrdinal,
    pub payload: Vec<Member>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Repr {
    Unit,
    Int(u32),
    Text,
    View,
    Pointer,
    Record(Vec<Member>),
    Enum {
        tag_bits: u32,
        variants: Vec<Variant>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub repr: Repr,
    pub size: u64,
    pub align: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Passing {
    Text,
    View,
    Pointer,
    Scalar(u32),
    Storage,
}

impl Layout {
    pub fn passing(&self) -> Option<Passing> {
        match self.repr {
            Repr::Unit => None,
            Repr::Int(bits) => Some(Passing::Scalar(bits)),
            Repr::Text => Some(Passing::Text),
            Repr::View => Some(Passing::View),
            Repr::Pointer => Some(Passing::Pointer),
            Repr::Record(_) | Repr::Enum { .. } => Some(Passing::Storage),
        }
    }
}

impl Type {
    pub fn resolve(term: &TypeTerm<'_>, substitution: &[Type]) -> Option<Type> {
        Some(match term {
            TypeTerm::Primitive(intrinsic) => Type::Primitive(intrinsic.name()),
            TypeTerm::Parameter { position, .. } => substitution.get(*position)?.clone(),
            TypeTerm::Reference { mutable, referent } => Type::Reference {
                mutable: *mutable,
                referent: Box::new(Type::resolve(referent, substitution)?),
            },
            TypeTerm::Nominal {
                declaration,
                arguments,
            } => Type::Nominal {
                declaration: Declared(DeclarationId::clone(declaration)),
                arguments: Type::resolve_all(arguments, substitution)?,
            },
            TypeTerm::Tuple(elements) => Type::Tuple(Type::resolve_all(elements, substitution)?),
            TypeTerm::Variant { parent, .. } => Type::resolve(parent, substitution)?,
            TypeTerm::Callable { .. } => return None,
        })
    }

    fn resolve_all(
        terms: &[compiler::analysis::Type<'_>],
        substitution: &[Type],
    ) -> Option<Vec<Type>> {
        terms
            .iter()
            .map(|term| Type::resolve(term, substitution))
            .collect()
    }
}

pub(crate) fn kind_tag(kind: DeclarationKind) -> &'static str {
    match kind {
        DeclarationKind::Record => "record",
        DeclarationKind::Enum => "enum",
        DeclarationKind::Family => "family",
        DeclarationKind::Function => "function",
        DeclarationKind::Implementation => "implementation",
        DeclarationKind::Variant => "variant",
        DeclarationKind::Field => "field",
        DeclarationKind::Parameter => "parameter",
        DeclarationKind::TypeParameter => "typeparameter",
        DeclarationKind::Binding => "binding",
        DeclarationKind::Expectation => "expectation",
        DeclarationKind::Startup => "startup",
    }
}

pub(crate) fn origin_tag(origin: Origin) -> &'static str {
    match origin {
        Origin::Application => "app",
        Origin::Standard => "std",
    }
}

impl fmt::Display for Type {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Primitive(name) => formatter.write_str(name),
            Type::Reference { mutable, referent } => {
                write!(
                    formatter,
                    "&{}{referent}",
                    if *mutable { "mut " } else { "" }
                )
            }
            Type::Nominal {
                declaration,
                arguments,
            } => {
                write!(
                    formatter,
                    "{}:{}:{}",
                    origin_tag(declaration.module.origin),
                    declaration.module.path,
                    declaration.start
                )?;
                list(formatter, arguments, "<", ">")
            }
            Type::Tuple(elements) => list(formatter, elements, "[", "]"),
        }
    }
}

fn list(
    formatter: &mut fmt::Formatter<'_>,
    types: &[Type],
    open: &str,
    close: &str,
) -> fmt::Result {
    if types.is_empty() && open == "<" {
        return Ok(());
    }
    formatter.write_str(open)?;
    for (at, ty) in types.iter().enumerate() {
        if at > 0 {
            formatter.write_str(",")?;
        }
        write!(formatter, "{ty}")?;
    }
    formatter.write_str(close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_render_without_debug_output() {
        let ty = Type::Tuple(vec![
            Type::Primitive("string"),
            Type::Reference {
                mutable: true,
                referent: Box::new(Type::Primitive("i32")),
            },
        ]);
        assert_eq!(ty.to_string(), "[string,&mut i32]");
    }
}
