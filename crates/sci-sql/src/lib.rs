//! Static SQL schema, plan and cost contracts.
pub mod ddl;
pub mod estimate;
pub mod orm;
pub mod plan;
pub mod query;
pub mod schema;

pub use ddl::apply_ddl;
pub use estimate::SqlExternalCosts;
pub use orm::{extract_prisma, extract_sqlalchemy, extract_typeorm};
pub use plan::{Access, Op, Plan};
pub use query::{analyze, classify_query, SqlFinding, SqlFindingKind};
pub use schema::{Dialect, Index, Schema, SqlError, Table, TableId};

#[cfg(test)]
mod tests {
    use super::*;
    use sci_cost::v3::{Cost6, ExternalCosts, SiteKey};

    #[test]
    fn external_costs_are_site_specific() {
        let mut costs = SqlExternalCosts::default();
        let key = SiteKey {
            module: "test.py".into(),
            function: 1,
            inst: 0,
        };
        assert_eq!(costs.lookup(&key), None);
        costs.0.insert(key.clone(), Cost6::zero());
        assert_eq!(costs.lookup(&key), Some(Cost6::zero()));
    }

    #[test]
    fn orm_grammars_load_and_parse() {
        let mut parser = tree_sitter::Parser::new();
        for (grammar, source) in [
            (tree_sitter_python::LANGUAGE, "class Row: pass"),
            (
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
                "class Row { id: number; }",
            ),
            (tree_sitter_typescript::LANGUAGE_TSX, "const row = <Row />;"),
        ] {
            parser.set_language(&grammar.into()).unwrap();
            assert!(!parser.parse(source, None).unwrap().root_node().has_error());
        }
    }
}
