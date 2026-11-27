//! Replies as typed values instead of prose.

use anyhow::{Context as _, anyhow, bail};
use futures::StreamExt as _;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{ChatModel, Event, Request, StopReason};

/// Constraints providers reject in an output schema. The type itself still
/// checks them when the reply is decoded.
const UNSUPPORTED: &[&str] =
    &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "multipleOf", "minLength", "maxLength", "minItems", "maxItems"];

/// The JSON Schema for `T` in the form providers accept for structured
/// output: objects closed to extra fields, and no numeric or length limits.
pub fn schema_for<T: JsonSchema>() -> Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(T)).unwrap_or_default();
    if let Some(root) = schema.as_object_mut() {
        root.remove("$schema");
        root.remove("title");
    }
    tidy(&mut schema);
    schema
}

fn tidy(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            for key in UNSUPPORTED {
                object.remove(*key);
            }
            // Rust's integer and float widths, which are not JSON Schema formats.
            let numeric = object.get("format").and_then(Value::as_str).is_some_and(|format| {
                format.starts_with("int") || format.starts_with("uint") || matches!(format, "float" | "double")
            });
            if numeric {
                object.remove("format");
            }
            if object.contains_key("properties") && !object.contains_key("additionalProperties") {
                object.insert("additionalProperties".into(), Value::Bool(false));
            }
            for (key, value) in object.iter_mut() {
                // `properties` and `$defs` map names to schemas; a property
                // may itself be called `minimum`, so only its value is tidied.
                if matches!(key.as_str(), "properties" | "$defs" | "definitions") {
                    value.as_object_mut().into_iter().flatten().for_each(|(_, schema)| tidy(schema));
                } else {
                    tidy(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(tidy),
        _ => {}
    }
}

/// Asks `model` for a reply shaped like `T` and decodes it.
///
/// Use this to pull fields out of text, classify, or get any answer your
/// code will read rather than a person. Describe what you want in the
/// request's messages; doc comments on `T`'s fields reach the model too.
///
/// ```no_run
/// # async fn run(model: &dyn forge_ai::ChatModel) -> anyhow::Result<()> {
/// use forge_ai::{ChatMessage, Request, extract};
///
/// #[derive(serde::Deserialize, schemars::JsonSchema)]
/// struct Contact {
///     name: String,
///     /// Lowercase.
///     email: String,
/// }
///
/// let request = Request::new(vec![ChatMessage::user("Jane Doe <JANE@CO.COM> wants a demo.")]);
/// let contact: Contact = extract(model, request).await?;
/// # Ok(())
/// # }
/// ```
pub async fn extract<T: DeserializeOwned + JsonSchema>(model: &dyn ChatModel, mut request: Request) -> anyhow::Result<T> {
    request.output_schema = Some(schema_for::<T>());
    let mut events = model.stream(request);
    while let Some(event) = events.next().await {
        let Event::Finished(finish) = event? else { continue };
        if finish.stop == StopReason::MaxTokens {
            // Half a JSON document is no use to anyone.
            bail!("the reply was cut off at the output limit before it was complete");
        }
        let text = finish.message.text();
        return serde_json::from_str(text.trim()).with_context(|| format!("the model's reply did not match the expected shape: {text}"));
    }
    Err(anyhow!("the model's reply ended without finishing"))
}

/// A value that satisfies `schema`, as plainly as possible. The offline
/// model replies with this when asked for structured output.
pub(crate) fn placeholder(schema: &Value) -> Value {
    fill(schema, schema, 0)
}

fn fill(schema: &Value, root: &Value, depth: usize) -> Value {
    if depth > 16 {
        return Value::Null;
    }
    if let Some(reference) = schema["$ref"].as_str() {
        let target = reference.trim_start_matches("#/").split('/').fold(root, |at, key| &at[key]);
        return fill(target, root, depth + 1);
    }
    if let Some(first) = schema["enum"].as_array().and_then(|values| values.first()) {
        return first.clone();
    }
    if !schema["const"].is_null() {
        return schema["const"].clone();
    }
    for key in ["anyOf", "oneOf", "allOf"] {
        let options = schema[key].as_array();
        if let Some(option) = options.and_then(|options| options.iter().find(|option| option["type"] != "null")) {
            return fill(option, root, depth + 1);
        }
    }
    let kind = match &schema["type"] {
        Value::String(kind) => kind.as_str(),
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).find(|kind| *kind != "null").unwrap_or("null"),
        _ if schema["properties"].is_object() => "object",
        _ => "null",
    };
    match kind {
        "object" => {
            let properties = schema["properties"].as_object();
            let fields = properties.into_iter().flatten().map(|(name, property)| (name.clone(), fill(property, root, depth + 1)));
            Value::Object(fields.collect())
        }
        "array" => Value::Array(Vec::new()),
        "string" => Value::String(String::new()),
        "integer" | "number" => Value::from(0),
        "boolean" => Value::Bool(false),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    #[derive(Debug, PartialEq, Deserialize, JsonSchema)]
    enum Plan {
        Free,
        Pro,
    }

    #[derive(Debug, PartialEq, Deserialize, JsonSchema)]
    struct Address {
        city: String,
    }

    #[derive(Debug, PartialEq, Deserialize, JsonSchema)]
    struct Contact {
        /// The person's full name.
        name: String,
        age: u8,
        score: f32,
        plan: Plan,
        nickname: Option<String>,
        addresses: Vec<Address>,
        home: Address,
        /// A field named like a constraint must survive.
        minimum: bool,
    }

    #[test]
    fn schemas_are_closed_keep_descriptions_and_lose_what_providers_reject() {
        let schema = schema_for::<Contact>();
        let text = schema.to_string();
        assert!(schema.get("$schema").is_none() && schema.get("title").is_none());
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"]["name"]["description"], "The person's full name.");
        // `u8` would otherwise carry a format and a 0 to 255 range.
        let age = &schema["properties"]["age"];
        assert_eq!(age["type"], "integer");
        assert!(age.get("format").is_none() && age.get("minimum").is_none() && age.get("maximum").is_none(), "{age}");
        assert!(schema["properties"]["score"].get("format").is_none());
        assert_eq!(schema["properties"]["minimum"]["type"], "boolean");
        // Nested types are closed too.
        assert!(text.matches("\"additionalProperties\":false").count() >= 2, "{text}");
        let required: Vec<&str> = schema["required"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(required.contains(&"name") && !required.contains(&"nickname"));
    }

    #[test]
    fn a_placeholder_decodes_into_the_type_its_schema_came_from() {
        let value = placeholder(&schema_for::<Contact>());
        let contact: Contact = serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{error}: {value}"));
        assert_eq!(contact.plan, Plan::Free);
        assert_eq!(contact.home, Address { city: String::new() });
        assert_eq!(placeholder(&json!({"type": ["null", "integer"]})), json!(0));
    }
}
