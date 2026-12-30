//! Maps `information_schema` rows to the details of one table or view.

use kestrel_core::{CoreResult, ForeignKey, ObjectColumn, ObjectIndex, TriggerInfo};
use mysql_async::Row;

use crate::metadata;
use crate::provider::column;

/// The table or view being described.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub schema: String,
    pub name: String,
    pub kind: &'static str,
    pub row_estimate: Option<u64>,
    /// Whether `Users` and `users` are two tables on this server.
    case_sensitive: bool,
    /// Whether column defaults are reported as SQL text instead of plain values.
    sql_defaults: bool,
}

impl Header {
    /// Picks the requested object from the rows of [`metadata::OBJECT_HEADER`].
    ///
    /// Catalog lookups can ignore case even when table names do not, so names are compared again.
    pub(crate) fn find(rows: &[Row], schema: Option<&str>, name: &str) -> CoreResult<Option<Self>> {
        for row in rows {
            let table_type: String = column(row, 2)?;
            let version: String = column(row, 4)?;
            let header = Self {
                schema: column(row, 0)?,
                name: column(row, 1)?,
                kind: metadata::table_kind(&table_type),
                row_estimate: column(row, 3)?,
                case_sensitive: column::<u8>(row, 5)? == 0,
                sql_defaults: reports_sql_defaults(&version),
            };
            if header.is(schema.unwrap_or(&header.schema), name) {
                return Ok(Some(header));
            }
        }
        Ok(None)
    }

    /// Whether `schema.name` is this object.
    fn is(&self, schema: &str, name: &str) -> bool {
        let same = |left: &str, right: &str| {
            left == right || (!self.case_sensitive && left.to_lowercase() == right.to_lowercase())
        };
        same(&self.schema, schema) && same(&self.name, name)
    }

    /// Keeps the rows whose first two columns name this object.
    pub(crate) fn own_rows(&self, rows: Vec<Row>) -> CoreResult<Vec<Row>> {
        let mut own = Vec::with_capacity(rows.len());
        for row in rows {
            let (schema, name): (String, String) = (column(&row, 0)?, column(&row, 1)?);
            if self.is(&schema, &name) {
                own.push(row);
            }
        }
        Ok(own)
    }

    /// Maps the rows of [`metadata::OBJECT_COLUMNS`].
    pub(crate) fn columns(
        &self,
        rows: &[Row],
        indexes: &[IndexPart],
    ) -> CoreResult<Vec<ObjectColumn>> {
        rows.iter()
            .map(|row| {
                let name: String = column(row, 2)?;
                let data_type: String = column(row, 3)?;
                let nullable: String = column(row, 5)?;
                let default: Option<String> = column(row, 6)?;
                let extra: String = column(row, 7)?;
                Ok(ObjectColumn {
                    // `column_key` also says PRI for a unique key when there is no primary key.
                    is_pk: indexes
                        .iter()
                        .any(|part| part.is_primary() && part.column.as_ref() == Some(&name)),
                    name,
                    sql_type: column(row, 4)?,
                    nullable: nullable == "YES",
                    default: default.and_then(|value| {
                        default_text(value, &data_type, &extra, self.sql_defaults)
                    }),
                    identity: extra.to_ascii_lowercase().contains("auto_increment"),
                })
            })
            .collect()
    }

    /// Maps the rows of [`metadata::OBJECT_REFERENCED_BY`].
    pub(crate) fn referenced_by(&self, rows: &[Row]) -> CoreResult<Vec<ForeignKey>> {
        let mut parts = ForeignKeyPart::from_rows(rows)?;
        parts.retain(|part| self.is(&part.ref_schema, &part.ref_table));
        Ok(group_foreign_keys(parts))
    }
}

/// MariaDB reports defaults as SQL text since 10.2.7; MySQL and older versions report the value.
fn reports_sql_defaults(version: &str) -> bool {
    if !version.contains("MariaDB") {
        return false;
    }
    // Some versions put a fixed MySQL version in front for old clients.
    let version = version.strip_prefix("5.5.5-").unwrap_or(version);
    let mut numbers = version
        .split(|ch: char| !ch.is_ascii_digit())
        .map(|part| part.parse::<u32>().unwrap_or(0));
    let mut next = || numbers.next().unwrap_or(0);
    (next(), next(), next()) >= (10, 2, 7)
}

/// Formats a column default the way it would be written in SQL.
fn default_text(value: String, data_type: &str, extra: &str, sql_defaults: bool) -> Option<String> {
    if sql_defaults {
        // A nullable column without a default is reported as NULL.
        return (value != "NULL").then_some(value);
    }
    let plain = match data_type.to_ascii_lowercase().as_str() {
        _ if extra.contains("DEFAULT_GENERATED") => true,
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "decimal" | "float"
        | "double" | "bit" | "year" => true,
        "timestamp" | "datetime" => value.to_ascii_uppercase().starts_with("CURRENT_TIMESTAMP"),
        "binary" | "varbinary" => value.starts_with("0x"),
        _ => false,
    };
    Some(if plain {
        value
    } else {
        format!("'{}'", value.replace('\'', "''"))
    })
}

/// One column of an index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexPart {
    index: String,
    unique: bool,
    position: u64,
    /// `None` for an expression.
    column: Option<String>,
    /// Number of indexed characters when only the start of the column is indexed.
    prefix: Option<u64>,
    expression: Option<String>,
}

impl IndexPart {
    /// Maps the rows of [`metadata::OBJECT_INDEXES`].
    pub(crate) fn from_rows(rows: &[Row]) -> CoreResult<Vec<Self>> {
        rows.iter()
            .map(|row| {
                Ok(Self {
                    index: column(row, 2)?,
                    unique: column::<u8>(row, 3)? == 0,
                    position: column(row, 4)?,
                    column: column(row, 5)?,
                    prefix: column(row, 6)?,
                    expression: None,
                })
            })
            .collect()
    }

    /// Adds the rows of [`metadata::OBJECT_INDEX_EXPRESSIONS`].
    pub(crate) fn add_expressions(parts: &mut [Self], rows: &[Row]) -> CoreResult<()> {
        for row in rows {
            let (index, position): (String, u64) = (column(row, 2)?, column(row, 3)?);
            let part = parts
                .iter_mut()
                .find(|part| part.index == index && part.position == position);
            if let Some(part) = part {
                part.expression = column(row, 4)?;
            }
        }
        Ok(())
    }

    pub(crate) fn is_expression(&self) -> bool {
        self.column.is_none()
    }

    fn is_primary(&self) -> bool {
        self.index == "PRIMARY"
    }

    fn label(&self) -> String {
        match (&self.column, self.prefix) {
            (Some(column), Some(length)) => format!("{column}({length})"),
            (Some(column), None) => column.clone(),
            (None, _) => self
                .expression
                .clone()
                .unwrap_or("(expression)".to_string()),
        }
    }
}

/// Groups index columns, which arrive in index order, with the primary key first.
pub(crate) fn group_indexes(parts: &[IndexPart]) -> Vec<ObjectIndex> {
    let mut indexes: Vec<ObjectIndex> = parts
        .chunk_by(|left, right| left.index == right.index)
        .map(|parts| ObjectIndex {
            name: parts[0].index.clone(),
            unique: parts[0].unique,
            primary: parts[0].is_primary(),
            columns: parts.iter().map(IndexPart::label).collect(),
            included: Vec::new(),
        })
        .collect();
    indexes.sort_by_key(|index| !index.primary);
    indexes
}

/// One column pair of a foreign key. The order of the fields is the sort order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ForeignKeyPart {
    schema: String,
    table: String,
    name: String,
    position: u64,
    column: String,
    ref_schema: String,
    ref_table: String,
    ref_column: String,
}

impl ForeignKeyPart {
    fn from_rows(rows: &[Row]) -> CoreResult<Vec<Self>> {
        rows.iter()
            .map(|row| {
                Ok(Self {
                    schema: column(row, 0)?,
                    table: column(row, 1)?,
                    name: column(row, 2)?,
                    position: column(row, 3)?,
                    column: column(row, 4)?,
                    ref_schema: column(row, 5)?,
                    ref_table: column(row, 6)?,
                    ref_column: column(row, 7)?,
                })
            })
            .collect()
    }
}

/// Maps the rows of [`metadata::OBJECT_FOREIGN_KEYS`].
pub(crate) fn foreign_keys(rows: &[Row]) -> CoreResult<Vec<ForeignKey>> {
    Ok(group_foreign_keys(ForeignKeyPart::from_rows(rows)?))
}

/// Groups column pairs into foreign keys.
///
/// MySQL hides the columns an account may not read. A key with such a gap would lead to the wrong
/// rows, so it is left out.
fn group_foreign_keys(mut parts: Vec<ForeignKeyPart>) -> Vec<ForeignKey> {
    parts.sort();
    parts
        .chunk_by(|left, right| {
            (&left.schema, &left.table, &left.name) == (&right.schema, &right.table, &right.name)
        })
        .filter(|parts| {
            (1..)
                .zip(*parts)
                .all(|(position, part)| part.position == position)
        })
        .map(|parts| ForeignKey {
            name: parts[0].name.clone(),
            schema: parts[0].schema.clone(),
            table: parts[0].table.clone(),
            columns: parts.iter().map(|part| part.column.clone()).collect(),
            ref_schema: parts[0].ref_schema.clone(),
            ref_table: parts[0].ref_table.clone(),
            ref_columns: parts.iter().map(|part| part.ref_column.clone()).collect(),
        })
        .collect()
}

/// Maps the rows of [`metadata::OBJECT_TRIGGERS`].
pub(crate) fn triggers(rows: &[Row]) -> CoreResult<Vec<TriggerInfo>> {
    rows.iter()
        .map(|row| {
            let events: String = column(row, 4)?;
            Ok(TriggerInfo {
                name: column(row, 2)?,
                timing: column(row, 3)?,
                // MariaDB 12 lists several events of one trigger as `UPDATE,DELETE`.
                events: events
                    .split(',')
                    .map(|event| event.trim().to_string())
                    .collect(),
                enabled: true,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(case_sensitive: bool) -> Header {
        Header {
            schema: "shop".to_string(),
            name: "Users".to_string(),
            kind: "table",
            row_estimate: None,
            case_sensitive,
            sql_defaults: false,
        }
    }

    #[test]
    fn names_match_like_the_server_compares_them() {
        assert!(header(true).is("shop", "Users"));
        assert!(!header(true).is("shop", "users"));
        assert!(!header(true).is("Shop", "Users"));
        assert!(header(false).is("SHOP", "users"));
        assert!(!header(false).is("shop", "user"));
    }

    #[test]
    fn only_newer_mariadb_versions_report_sql_defaults() {
        for version in [
            "10.2.7-MariaDB",
            "12.3.2-MariaDB",
            "5.5.5-10.6.8-MariaDB-log",
        ] {
            assert!(reports_sql_defaults(version), "{version}");
        }
        for version in [
            "8.4.10",
            "5.6.51-log",
            "10.2.6-MariaDB",
            "10.1.48-MariaDB",
            "MariaDB",
        ] {
            assert!(!reports_sql_defaults(version), "{version}");
        }
    }

    #[test]
    fn plain_defaults_are_written_as_sql() {
        let text = |value: &str, data_type: &str, extra: &str| {
            default_text(value.to_string(), data_type, extra, false).unwrap()
        };
        assert_eq!(text("it's", "varchar", ""), "'it''s'");
        assert_eq!(text("", "varchar", ""), "''");
        assert_eq!(text("NULL", "varchar", ""), "'NULL'");
        assert_eq!(text("0x6162", "varchar", ""), "'0x6162'");
        assert_eq!(
            text("CURRENT_TIMESTAMP", "varchar", ""),
            "'CURRENT_TIMESTAMP'"
        );
        assert_eq!(text("uuid()", "varchar", "DEFAULT_GENERATED"), "uuid()");
        assert_eq!(text("b", "enum", ""), "'b'");
        assert_eq!(text("-1.50", "decimal", ""), "-1.50");
        assert_eq!(text("b'101'", "bit", ""), "b'101'");
        assert_eq!(text("0x6162", "varbinary", ""), "0x6162");
        assert_eq!(
            text("2020-01-01 00:00:00", "datetime", ""),
            "'2020-01-01 00:00:00'"
        );
        assert_eq!(
            text("CURRENT_TIMESTAMP(6)", "datetime", ""),
            "CURRENT_TIMESTAMP(6)"
        );
    }

    #[test]
    fn sql_defaults_are_kept_except_null() {
        let text = |value: &str| default_text(value.to_string(), "varchar", "", true);
        assert_eq!(text("'it''s'").as_deref(), Some("'it''s'"));
        assert_eq!(text("'NULL'").as_deref(), Some("'NULL'"));
        assert_eq!(text("NULL"), None);
    }

    fn index_part(index: &str, position: u64, column: Option<&str>) -> IndexPart {
        IndexPart {
            index: index.to_string(),
            unique: index == "PRIMARY",
            position,
            column: column.map(str::to_string),
            prefix: None,
            expression: None,
        }
    }

    #[test]
    fn indexes_list_the_primary_key_first_and_describe_every_part() {
        let mut prefixed = index_part("by_name", 1, Some("name"));
        prefixed.prefix = Some(10);
        let mut expression = index_part("by_name", 2, None);
        expression.expression = Some("(`a` + 1)".to_string());
        let indexes = group_indexes(&[
            prefixed,
            expression,
            index_part("by_name", 3, None),
            index_part("PRIMARY", 1, Some("b")),
            index_part("PRIMARY", 2, Some("a")),
        ]);

        assert_eq!(indexes.len(), 2);
        assert!(indexes[0].primary && indexes[0].unique);
        assert_eq!(indexes[0].columns, ["b", "a"]);
        assert_eq!(indexes[1].name, "by_name");
        assert!(!indexes[1].primary && !indexes[1].unique);
        assert_eq!(
            indexes[1].columns,
            ["name(10)", "(`a` + 1)", "(expression)"]
        );
    }

    fn key_part(table: &str, name: &str, position: u64) -> ForeignKeyPart {
        ForeignKeyPart {
            schema: "shop".to_string(),
            table: table.to_string(),
            name: name.to_string(),
            position,
            column: format!("c{position}"),
            ref_schema: "core".to_string(),
            ref_table: "parents".to_string(),
            ref_column: format!("r{position}"),
        }
    }

    #[test]
    fn foreign_keys_are_grouped_per_table_in_column_order() {
        // MariaDB 12 allows the same key name in several tables.
        let keys = group_foreign_keys(vec![
            key_part("orders", "fk", 2),
            key_part("items", "fk", 1),
            key_part("orders", "fk", 1),
        ]);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].table, "items");
        assert_eq!(keys[1].table, "orders");
        assert_eq!(keys[1].columns, ["c1", "c2"]);
        assert_eq!(keys[1].ref_columns, ["r1", "r2"]);
        assert_eq!(
            (keys[1].ref_schema.as_str(), keys[1].ref_table.as_str()),
            ("core", "parents")
        );
    }

    #[test]
    fn foreign_keys_with_hidden_columns_are_left_out() {
        let keys = group_foreign_keys(vec![
            key_part("orders", "gap", 1),
            key_part("orders", "gap", 3),
            key_part("orders", "no_start", 2),
            key_part("orders", "whole", 1),
        ]);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].name, "whole");
    }
}
