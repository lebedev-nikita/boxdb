//! SQL functions that build JSON documents. Documents stay opaque: no SQL
//! function reads or edits their contents.
//!
//! Results carry SQLite's JSON subtype, so a document passed directly to another
//! JSON function nests as JSON rather than as a string. Like SQLite, the subtype
//! does not survive storage, views read through FROM, or CTEs; `json(x)` marks
//! such text as a document again.
use crate::{Error, Result, Value, decimal, schema};
use rusqlite::{
    Connection,
    functions::{Aggregate, Context, FunctionFlags, SubType},
    types::{Value as SqlValue, ValueRef},
};

/// SQLite's JSON subtype, shared with SQLite's own JSON functions.
const JSON: u32 = b'J' as u32;

type Output = (Option<String>, SubType);

fn document(text: String) -> Output {
    (Some(text), Some(JSON))
}

fn sql<T>(result: Result<T>) -> rusqlite::Result<T> {
    result.map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
}

fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("strings serialize as JSON")
}

fn number(value: f64) -> Result<String> {
    if !value.is_finite() {
        return Err(Error::new("JSON numbers must be finite".into()));
    }
    Ok(serde_json::to_string(&value).expect("finite numbers serialize as JSON"))
}

/// One SQL argument as a JSON scalar or, with the JSON subtype, a document.
enum Item {
    Null,
    /// A number or document, already JSON text.
    Raw(String),
    String(String),
}

/// BoxDB values use their typed array encoding.
fn item(ctx: &Context<'_>, index: usize) -> Result<Item> {
    if let ValueRef::Text(text) = ctx.get_raw(index)
        && ctx.get_subtype(index) == JSON
    {
        return Ok(Item::Raw(String::from_utf8_lossy(text).into_owned()));
    }
    let cell = SqlValue::try_from(ctx.get_cell(index)).map_err(Error::validation)?;
    Ok(match schema::native(cell) {
        Value::Null => Item::Null,
        Value::Integer(n) => Item::Raw(n.to_string()),
        Value::UnsignedInteger(n) => Item::Raw(n.to_string()),
        Value::Real(n) => Item::Raw(number(n)?),
        Value::Decimal(text) => Item::String(decimal::parse(&text)?.normalized().to_plain_string()),
        Value::Bytea(bytes) => Item::String(hex::encode(bytes)),
        Value::Text(text)
        | Value::Uuid(text)
        | Value::Instant(text)
        | Value::Date(text)
        | Value::Time(text)
        | Value::DateTime(text)
        | Value::Interval(text) => Item::String(text),
        value @ (Value::Boolean(_) | Value::Json(_) | Value::Array(_)) => {
            unreachable!("SQLite values never decode as {value:?}")
        }
    })
}

/// The JSON text for one SQL argument.
fn fragment(ctx: &Context<'_>, index: usize) -> Result<String> {
    Ok(match item(ctx, index)? {
        Item::Null => "null".into(),
        Item::Raw(text) => text,
        Item::String(text) => quote(&text),
    })
}

/// A `json_object` label: only TEXT, as in SQLite.
fn label(ctx: &Context<'_>, index: usize) -> Result<String> {
    match ctx.get_raw(index) {
        ValueRef::Text(text) => Ok(quote(&String::from_utf8_lossy(text))),
        _ => Err(Error::new("json_object() labels must be TEXT".into())),
    }
}

/// Validate JSON text and remove insignificant whitespace, keeping member order.
fn minify(text: &[u8]) -> Result<String> {
    serde_json::from_slice::<serde::de::IgnoredAny>(text)
        .map_err(|error| Error::new(format!("malformed JSON: {error}")))?;
    let mut output = Vec::with_capacity(text.len());
    let (mut string, mut escaped) = (false, false);
    for &byte in text {
        if string {
            output.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                string = false;
            }
        } else if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
            string = byte == b'"';
            output.push(byte);
        }
    }
    Ok(String::from_utf8(output).expect("validated JSON is UTF-8"))
}

fn json(ctx: &Context<'_>) -> Result<Output> {
    if ctx.get_subtype(0) == JSON {
        return fragment(ctx, 0).map(document);
    }
    match ctx.get_raw(0) {
        ValueRef::Null => Ok((None, None)),
        ValueRef::Text(text) => minify(text).map(document),
        ValueRef::Integer(_) | ValueRef::Real(_) => fragment(ctx, 0).map(document),
        ValueRef::Blob(_) => Err(Error::new("malformed JSON: expected JSON text".into())),
    }
}

fn object(ctx: &Context<'_>) -> Result<Output> {
    if !ctx.len().is_multiple_of(2) {
        return Err(Error::new(
            "json_object() requires an even number of arguments".into(),
        ));
    }
    let members = (0..ctx.len())
        .step_by(2)
        .map(|index| {
            Ok(format!(
                "{}:{}",
                label(ctx, index)?,
                fragment(ctx, index + 1)?
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(document(format!("{{{}}}", members.join(","))))
}

fn array(ctx: &Context<'_>) -> Result<Output> {
    let items = (0..ctx.len())
        .map(|index| fragment(ctx, index))
        .collect::<Result<Vec<_>>>()?;
    Ok(document(format!("[{}]", items.join(","))))
}

/// `json_group_array(value)`: rows in visiting order; no rows give `[]`.
struct GroupArray;

impl Aggregate<Vec<String>, Output> for GroupArray {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<Vec<String>> {
        Ok(vec![])
    }
    fn step(&self, ctx: &mut Context<'_>, items: &mut Vec<String>) -> rusqlite::Result<()> {
        items.push(sql(fragment(ctx, 0))?);
        Ok(())
    }
    fn finalize(
        &self,
        _: &mut Context<'_>,
        items: Option<Vec<String>>,
    ) -> rusqlite::Result<Output> {
        Ok(document(format!(
            "[{}]",
            items.unwrap_or_default().join(",")
        )))
    }
}

/// `json_group_object(label, value)`: members in visiting order; no rows give `{}`.
/// Labels convert to text and NULL labels skip the row, as in SQLite.
struct GroupObject;

impl Aggregate<Vec<String>, Output> for GroupObject {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<Vec<String>> {
        Ok(vec![])
    }
    fn step(&self, ctx: &mut Context<'_>, members: &mut Vec<String>) -> rusqlite::Result<()> {
        let label = match sql(item(ctx, 0))? {
            Item::Null => return Ok(()),
            Item::Raw(text) | Item::String(text) => quote(&text),
        };
        members.push(format!("{label}:{}", sql(fragment(ctx, 1))?));
        Ok(())
    }
    fn finalize(
        &self,
        _: &mut Context<'_>,
        members: Option<Vec<String>>,
    ) -> rusqlite::Result<Output> {
        Ok(document(format!(
            "{{{}}}",
            members.unwrap_or_default().join(",")
        )))
    }
}

pub(crate) fn register(db: &Connection) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_INNOCUOUS
        | FunctionFlags::SQLITE_SUBTYPE
        | FunctionFlags::SQLITE_RESULT_SUBTYPE;
    db.create_scalar_function("json", 1, flags, |ctx| sql(json(ctx)))?;
    db.create_scalar_function("json_quote", 1, flags, |ctx| {
        sql(fragment(ctx, 0).map(document))
    })?;
    db.create_scalar_function("json_object", -1, flags, |ctx| sql(object(ctx)))?;
    db.create_scalar_function("json_array", -1, flags, |ctx| sql(array(ctx)))?;
    db.create_aggregate_function("json_group_array", 1, flags, GroupArray)?;
    db.create_aggregate_function("json_group_object", 2, flags, GroupObject)?;
    Ok(())
}
