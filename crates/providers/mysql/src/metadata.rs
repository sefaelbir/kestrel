//! Catalog queries used by the MySQL provider.
//!
//! MySQL has no schema level below the database: `information_schema` calls databases schemas.

/// Lists accessible databases, system databases last.
///
/// The first one becomes the start database of profiles that do not name one.
pub const LIST_DATABASES: &str = "\
SELECT schema_name
FROM information_schema.schemata
ORDER BY LOWER(schema_name) IN ('information_schema', 'mysql', 'performance_schema', 'sys'),
         schema_name";

/// Lists tables and views with the storage engine's row estimate.
///
/// The parameter is an optional database name; `NULL` lists the current database. MariaDB
/// sequences also appear in this catalog and are left out.
pub const LIST_TABLES: &str = "\
SELECT table_name, table_type, table_rows
FROM information_schema.tables
WHERE table_schema = COALESCE(?, DATABASE())
  AND table_type <> 'SEQUENCE'
ORDER BY table_name";

/// Lists the columns of one relation.
///
/// Parameters are an optional database name and the relation name.
pub const DESCRIBE_TABLE: &str = "\
SELECT column_name, column_type, is_nullable
FROM information_schema.columns
WHERE table_schema = COALESCE(?, DATABASE())
  AND table_name = ?
ORDER BY ordinal_position";

/// Describes the table behind an editable result.
///
/// Parameters are the database and table name.
pub const EDIT_TABLE: &str = "\
SELECT t.table_type, COALESCE(e.transactions, 'NO') = 'YES'
FROM information_schema.tables t
LEFT JOIN information_schema.engines e ON e.engine = t.engine
WHERE t.table_schema = ? AND t.table_name = ?";

/// Lists the columns of the table behind an editable result.
///
/// Parameters are the database and table name.
pub const EDIT_COLUMNS: &str = "\
SELECT table_name, column_name, data_type, column_type, is_nullable, extra
FROM information_schema.columns
WHERE table_schema = ? AND table_name = ?
ORDER BY ordinal_position";

/// Lists the primary key columns of the table behind an editable result.
///
/// Parameters are the database and table name. This is not joined to [`EDIT_COLUMNS`], because
/// MariaDB then reads the indexes of every database.
pub const EDIT_KEY: &str = "\
SELECT table_name, column_name, seq_in_index
FROM information_schema.statistics
WHERE table_schema = ? AND table_name = ? AND index_name = 'PRIMARY'";

/// Finds one table or view and the server settings needed to read the rest of its catalog rows.
///
/// Parameters are an optional database name and the object name. The queries below take the names
/// found here and start with the database and the table each row belongs to. They are not joined,
/// because MariaDB then reads every database.
pub const OBJECT_HEADER: &str = "\
SELECT table_schema, table_name, table_type, table_rows, VERSION(), @@lower_case_table_names
FROM information_schema.tables
WHERE table_schema = COALESCE(?, DATABASE()) AND table_name = ?";

/// Lists the columns of one object. Parameters are the database and object name.
pub const OBJECT_COLUMNS: &str = "\
SELECT table_schema, table_name, column_name, data_type, column_type, is_nullable,
       column_default, extra
FROM information_schema.columns
WHERE table_schema = ? AND table_name = ?
ORDER BY ordinal_position";

/// Lists the index columns of one table. Parameters are the database and table name.
pub const OBJECT_INDEXES: &str = "\
SELECT table_schema, table_name, index_name, non_unique, seq_in_index, column_name, sub_part
FROM information_schema.statistics
WHERE table_schema = ? AND table_name = ?
ORDER BY index_name, seq_in_index";

/// Lists the indexed expressions of one table. Parameters are the database and table name.
///
/// Only MySQL 8 has expressions in indexes and the column to read them from.
pub const OBJECT_INDEX_EXPRESSIONS: &str = "\
SELECT table_schema, table_name, index_name, seq_in_index, expression
FROM information_schema.statistics
WHERE table_schema = ? AND table_name = ? AND expression IS NOT NULL";

/// Lists the foreign key columns of one table. Parameters are the database and table name.
pub const OBJECT_FOREIGN_KEYS: &str = "\
SELECT table_schema, table_name, constraint_name, ordinal_position, column_name,
       referenced_table_schema, referenced_table_name, referenced_column_name
FROM information_schema.key_column_usage
WHERE table_schema = ? AND table_name = ? AND referenced_table_name IS NOT NULL";

/// Lists the foreign key columns that reference one table.
///
/// Parameters are the database, the same database again and the table name. Only tables of the same
/// database are searched: MariaDB and MySQL 5 would open every table of the server otherwise.
pub const OBJECT_REFERENCED_BY: &str = "\
SELECT table_schema, table_name, constraint_name, ordinal_position, column_name,
       referenced_table_schema, referenced_table_name, referenced_column_name
FROM information_schema.key_column_usage
WHERE table_schema = ? AND referenced_table_schema = ? AND referenced_table_name = ?";

/// Lists the triggers of one table. Parameters are the database and table name.
///
/// Accounts without the `TRIGGER` privilege see none.
pub const OBJECT_TRIGGERS: &str = "\
SELECT event_object_schema, event_object_table, trigger_name, action_timing, event_manipulation
FROM information_schema.triggers
WHERE event_object_schema = ? AND event_object_table = ?
ORDER BY trigger_name";

/// Converts a catalog `table_type` to the kind shown in the explorer.
pub fn table_kind(table_type: &str) -> &'static str {
    match table_type {
        "VIEW" | "SYSTEM VIEW" => "view",
        "SEQUENCE" => "sequence",
        // `BASE TABLE` and MariaDB's `SYSTEM VERSIONED`.
        _ => "table",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_types_map_to_explorer_kinds() {
        assert_eq!(table_kind("BASE TABLE"), "table");
        assert_eq!(table_kind("SYSTEM VERSIONED"), "table");
        assert_eq!(table_kind("VIEW"), "view");
        assert_eq!(table_kind("SYSTEM VIEW"), "view");
        assert_eq!(table_kind("SEQUENCE"), "sequence");
    }
}
