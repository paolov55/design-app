//! What `list_app_commands` answers. The forms of everything the app can do are far
//! more than a model should read at once, so it gets an index first and then asks
//! for the names it needs.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

/// Parts of the app's answer that are not commands, given whole when asked for.
const SECTIONS: [&str; 5] = [
    "export_settings",
    "layout_choices",
    "photo_filters",
    "photo_filter_data",
    "layer_effects",
];

/// Types that hold every property of a layer. The index of properties stands for
/// them, so asking for one command does not bring all of them along.
const LAYER_TYPES: [(&str, &str); 2] = [
    (
        "Value",
        "one object with one of the names under `properties`, such as {\"opacity\": 0.5}",
    ),
    (
        "Props",
        "an object with any of the names under `properties`, such as {\"opacity\": 0.5, \
         \"fill\": [255, 0, 0, 255]}",
    ),
];

fn entries<'a>(schema: &'a Value, at: &str) -> impl Iterator<Item = &'a Value> {
    schema
        .pointer(at)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn command_name(entry: &Value) -> Option<&str> {
    entry.pointer("/properties/command/const")?.as_str()
}

fn property_name(entry: &Value) -> Option<&str> {
    let properties = entry.get("properties")?.as_object()?;
    properties.keys().next().map(String::as_str)
}

/// The first sentence of an entry's description, if it has one.
fn summary(description: Option<&Value>) -> String {
    let text = description.and_then(Value::as_str).unwrap_or_default();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.split_once(". ") {
        Some((first, _)) => format!("{first}."),
        None => text,
    }
}

/// Every name there is, with a few words on each.
fn index(full: &Value) -> Value {
    let commands: Map<String, Value> = entries(full, "/command/oneOf")
        .filter_map(|e| {
            Some((
                command_name(e)?.into(),
                summary(e.get("description")).into(),
            ))
        })
        .collect();
    let properties: Map<String, Value> = entries(full, "/command/$defs/Value/oneOf")
        .filter_map(|e| {
            let name = property_name(e)?;
            let about = e.get("properties")?.get(name)?.get("description");
            Some((name.into(), summary(about).into()))
        })
        .collect();
    let ids = |at: &str, key: &str| -> Vec<Value> {
        entries(full, at)
            .filter_map(|e| e.get(key).cloned())
            .collect()
    };
    json!({
        "how": full.get("how"),
        "next": "This is the index. Before using a name, call list_app_commands again with \
                 \"names\", such as [\"add_table\", \"warp\"], for its exact form.",
        "commands": commands,
        "properties": properties,
        "photo_filters": ids("/photo_filters", "id"),
        "layer_effects": ids("/layer_effects/types", "type"),
        "sections": SECTIONS,
    })
}

/// Drops what says nothing to a model: number widths and the defaults of whole
/// objects.
fn trim(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("format").is_some_and(Value::is_string) {
                map.remove("format");
            }
            if map.get("default").is_some_and(Value::is_object) {
                map.remove("default");
            }
            map.values_mut().for_each(trim);
        }
        Value::Array(items) => items.iter_mut().for_each(trim),
        _ => {}
    }
}

/// The names of the shared types that `value` points to.
fn references(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            let to = map.get("$ref").and_then(Value::as_str);
            if let Some(name) = to.and_then(|r| r.strip_prefix("#/$defs/")) {
                found.insert(name.into());
            }
            map.values().for_each(|v| references(v, found));
        }
        Value::Array(items) => items.iter().for_each(|v| references(v, found)),
        _ => {}
    }
}

/// The index, or the forms of `names`: commands, properties, sections or photo
/// filters.
pub fn answer(full: &Value, names: &[String]) -> Result<Value, String> {
    if names.is_empty() {
        return Ok(index(full));
    }
    let mut commands: Vec<&Value> = Vec::new();
    let mut properties: Vec<&Value> = Vec::new();
    let mut filters: Vec<&Value> = Vec::new();
    let mut sections = BTreeSet::new();
    let mut unknown = Vec::new();
    for name in names {
        let command = entries(full, "/command/oneOf").find(|e| command_name(e) == Some(name));
        let property =
            entries(full, "/command/$defs/Value/oneOf").find(|e| property_name(e) == Some(name));
        let filter = entries(full, "/photo_filters").find(|e| e["id"] == name.as_str());
        let section = SECTIONS.iter().find(|s| *s == name);
        if command.is_none() && property.is_none() && filter.is_none() && section.is_none() {
            unknown.push(name.as_str());
        }
        commands.extend(command);
        properties.extend(property);
        filters.extend(filter);
        sections.extend(section.copied());
        // Settings that the forms below only hint at.
        if property.is_some() && name == "effects" {
            sections.insert("layer_effects");
        }
        // Which ways of laying a format out this design offers.
        if name == "arrange_format" {
            sections.insert("layout_choices");
        }
    }
    if !unknown.is_empty() {
        return Err(format!(
            "there is nothing called {}; call list_app_commands without names for the index",
            unknown.join(", ")
        ));
    }
    // A property is of no use without the command that sets it.
    if !properties.is_empty() && !commands.iter().any(|e| command_name(e) == Some("set")) {
        commands.extend(entries(full, "/command/oneOf").find(|e| command_name(e) == Some("set")));
    }

    let mut wanted = BTreeSet::new();
    for entry in commands.iter().chain(&properties) {
        references(entry, &mut wanted);
    }
    let mut types = Map::new();
    while let Some(name) = wanted.pop_first() {
        if types.contains_key(&name) {
            continue;
        }
        let form = match LAYER_TYPES.iter().find(|(t, _)| *t == name) {
            Some((_, about)) => json!(about),
            None => full["command"]["$defs"][&name].clone(),
        };
        references(&form, &mut wanted);
        types.insert(name, form);
    }

    let mut answer = Map::new();
    let mut put = |key: &str, value: Value| {
        if value.as_array().is_some_and(|a| !a.is_empty())
            || value.as_object().is_some_and(|o| !o.is_empty())
            || value.is_string()
        {
            answer.insert(key.into(), value);
        }
    };
    put("how", full["how"].clone());
    put("commands", json!(commands));
    put("properties", json!(properties));
    put("$defs", Value::Object(types));
    for filter in &filters {
        if let Some(data) = filter["id"]
            .as_str()
            .map(|id| &full["photo_filter_data"][id])
            && !data.is_null()
        {
            sections.insert("photo_filter_data");
        }
    }
    put("photo_filters_asked", json!(filters));
    for section in sections {
        put(section, full[section].clone());
    }
    let mut answer = Value::Object(answer);
    trim(&mut answer);
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Value {
        json!({
            "how": "Send as an app command.",
            "command": {
                "oneOf": [
                    {"properties": {"command": {"const": "set"}, "value": {"$ref": "#/$defs/Value"}},
                     "description": "Changes one thing."},
                    {"properties": {"command": {"const": "add_qr"}, "rect": {"$ref": "#/$defs/Rect"}},
                     "description": "A QR code. Set it later."},
                ],
                "$defs": {
                    "Rect": {"properties": {"x": {"type": "number", "format": "float"}}},
                    "Warp": {"enum": ["arc"]},
                    "Value": {"oneOf": [
                        {"properties": {"warp": {"$ref": "#/$defs/Warp"}}},
                        {"properties": {"opacity": {"type": "number"}}},
                    ]},
                },
            },
            "photo_filters": [{"id": "curves"}, {"id": "invert"}],
            "photo_filter_data": {"curves": "points"},
            "layer_effects": {"types": [{"type": "drop_shadow"}]},
        })
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn the_index_names_everything_and_holds_no_forms() {
        let index = answer(&full(), &[]).unwrap();
        assert_eq!(index["commands"]["add_qr"], "A QR code.");
        assert!(index["properties"].get("warp").is_some());
        assert_eq!(index["photo_filters"], json!(["curves", "invert"]));
        assert_eq!(index["layer_effects"], json!(["drop_shadow"]));
        assert!(!index.to_string().contains("$defs"));
    }

    #[test]
    fn a_name_brings_its_form_and_only_the_types_it_needs() {
        let command = answer(&full(), &names(&["add_qr"])).unwrap();
        assert_eq!(command["commands"].as_array().unwrap().len(), 1);
        assert_eq!(
            command["$defs"]["Rect"]["properties"]["x"],
            json!({"type": "number"})
        );
        assert!(command["$defs"].get("Warp").is_none());

        // A property brings "set", without every other property.
        let property = answer(&full(), &names(&["warp"])).unwrap();
        assert_eq!(
            property["commands"][0]["properties"]["command"]["const"],
            "set"
        );
        assert_eq!(property["$defs"]["Warp"]["enum"], json!(["arc"]));
        assert!(property["$defs"]["Value"].is_string());

        let filter = answer(&full(), &names(&["curves"])).unwrap();
        assert_eq!(filter["photo_filter_data"]["curves"], "points");
        assert!(answer(&full(), &names(&["sparkle"])).is_err());
    }
}
