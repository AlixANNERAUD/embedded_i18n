use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;

use serde::Serialize;

#[derive(Default, Serialize)]
#[serde(untagged)]
enum Node<'a> {
    Text(&'a str),
    Map(BTreeMap<&'a str, Node<'a>>),
    #[default]
    Empty,
}

pub fn render(extension: &str, messages: &HashMap<String, String>) -> Result<String, String> {
    let mut root = BTreeMap::new();
    for (key, text) in messages {
        let mut path = key.split('.').peekable();
        // Keep a dotted key literal when nesting would change its meaning or collide with a value.
        if key.starts_with('.')
            || path
                .clone()
                .scan(String::new(), |prefix, part| {
                    if !prefix.is_empty() {
                        prefix.push('.');
                    }
                    prefix.push_str(part);
                    Some(prefix.clone())
                })
                .take(path.clone().count() - 1)
                .any(|prefix| messages.contains_key(&prefix))
        {
            root.insert(key.as_str(), Node::Text(text));
            continue;
        }
        let mut parent = &mut root;
        while let Some(part) = path.next() {
            if path.peek().is_none() {
                parent.insert(part, Node::Text(text));
                break;
            }
            let entry = parent.entry(part).or_default();
            if matches!(entry, Node::Empty) {
                *entry = Node::Map(BTreeMap::new());
            }
            match entry {
                Node::Map(children) => parent = children,
                _ => return Err(format!("cannot nest catalog key {key:?}")),
            }
        }
    }
    let mut rendered = match extension {
        "json" => serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?,
        // The parsers accept JSON flow syntax as YAML, but the emitter gives nested block layout.
        "yaml" | "yml" => {
            let mut output = String::new();
            yaml_rust2::YamlEmitter::new(&mut output)
                .dump(&as_yaml(&Node::Map(root)))
                .map_err(|error| error.to_string())?;
            output
        }
        "toml" => toml::to_string(&root).map_err(|error| error.to_string())?,
        _ => unreachable!("only structured catalogs have canonical layouts"),
    };
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Ok(rendered)
}

fn as_yaml(node: &Node<'_>) -> yaml_rust2::Yaml {
    use yaml_rust2::Yaml;
    match node {
        Node::Text(text) => Yaml::String((*text).to_owned()),
        Node::Map(children) => Yaml::Hash(
            children
                .iter()
                .map(|(key, value)| (Yaml::String((*key).to_owned()), as_yaml(value)))
                .collect(),
        ),
        Node::Empty => unreachable!("empty nodes are replaced during insertion"),
    }
}

pub fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let path = path.canonicalize()?;
    let parent = path.parent().expect("catalog file has a parent");
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.as_file()
        .set_permissions(std::fs::metadata(&path)?.permissions())?;
    file.write_all(text.as_bytes())?;
    file.persist(path)?;
    Ok(())
}
