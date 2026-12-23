//! Serde implementations for the wire records. The workspace enables serde core.

macro_rules! record {
    ($name:ident { $($field:ident),+ $(,)? }) => {
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                use serde::ser::SerializeStruct;
                let mut record = serializer.serialize_struct(stringify!($name), [$(stringify!($field)),+].len())?;
                $(record.serialize_field(stringify!($field), &self.$field)?;)+
                record.end()
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                struct Visitor;

                impl<'de> serde::de::Visitor<'de> for Visitor {
                    type Value = $name;

                    fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        out.write_str(stringify!($name))
                    }

                    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
                        use serde::de::Error;
                        $(let mut $field = None;)+
                        while let Some(key) = map.next_key::<String>()? {
                            match key.as_str() {
                                $(stringify!($field) => {
                                    if $field.is_some() {
                                        return Err(A::Error::duplicate_field(stringify!($field)));
                                    }
                                    $field = Some(map.next_value()?);
                                })+
                                _ => { map.next_value::<serde::de::IgnoredAny>()?; }
                            }
                        }
                        Ok($name { $($field: $field.ok_or_else(|| A::Error::missing_field(stringify!($field)))?,)+ })
                    }

                    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
                        use serde::de::Error;
                        Ok($name { $($field: seq.next_element()?.ok_or_else(|| A::Error::missing_field(stringify!($field)))?,)+ })
                    }
                }

                deserializer.deserialize_struct(stringify!($name), &[$(stringify!($field)),+], Visitor)
            }
        }
    };
}

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                serializer.serialize_str(match self { $(Self::$variant => $text),+ })
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                let value = <String as serde::Deserialize>::deserialize(deserializer)?;
                match value.as_str() {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(serde::de::Error::unknown_variant(&value, &[$($text),+])),
                }
            }
        }
    };
}

use super::*;

string_enum!(DepKind {
    Definition => "definition", Import => "import", Call => "call", Summary => "summary",
    ExternalOpaque => "external_opaque",
});
record!(ArtifactContext {
    domain,
    config_digest,
    frontend_version,
    ir_version,
    norm_version,
    model_version,
    verifier_version,
    assumptions_digest,
    profile_digest,
    params,
    law_digest
});
record!(ArtifactKey {
    unit_identity,
    code_digest,
    deps_scc_digest,
    language,
    ir_schema,
    context
});
record!(DepEdge {
    source,
    target,
    kind
});
record!(OpaqueScope {
    unit,
    scope,
    digest
});
record!(UnitNode {
    path,
    code_digest,
    interface_digest,
    summary_digest
});
record!(SnapshotInput {
    revision,
    files,
    units,
    edges,
    opaque_scopes
});
record!(Snapshot {
    id,
    input,
    artifacts
});
record!(BuildResult {
    snapshot,
    changed_paths,
    invalidated,
    rebuilt
});
