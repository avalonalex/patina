use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

/// A library's name as a primitive's qualified name has it: its parts with
/// dots between them, `scheme.base` for `(scheme base)`.
///
/// Two libraries never have one key (#979). A part with a character that
/// would not be told from what is around it is written between bars, as
/// Scheme writes such a symbol: `(scheme.eval)`, which has one part, is
/// `|scheme.eval|`. No key has a `/`, which ends it in a qualified name.
pub fn library_key(library: &[String]) -> String {
    let parts: Vec<Cow<'_, str>> = library.iter().map(|part| key_part(part)).collect();
    parts.join(".")
}

fn key_part(part: &str) -> Cow<'_, str> {
    if !part.is_empty() && !part.contains(['.', '/', '|', '\\']) {
        return Cow::Borrowed(part);
    }
    let mut key = String::from("|");
    for c in part.chars() {
        match c {
            '/' | '|' | '\\' => key.push_str(&format!("\\x{:x};", u32::from(c))),
            _ => key.push(c),
        }
    }
    key.push('|');
    Cow::Owned(key)
}

/// The key a registry has a primitive under: "library/name", the library's by
/// [`library_key`].
pub fn qualified_name(library: &[String], name: &str) -> String {
    format!("{}/{name}", library_key(library))
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Arity {
    Exact(usize),
    Min(usize),
    Range(usize, usize),
}

impl Procedure {
    /// A registry primitive as a procedure value. `registry_index` is the
    /// entry's index when the caller has it (the VM installs primitives
    /// eagerly), `None` to resolve lazily on first call.
    pub fn primitive(
        name: &'static str,
        arity: Arity,
        qualified_name: Rc<str>,
        registry_index: Option<usize>,
    ) -> Rc<Self> {
        Rc::new(Procedure::Primitive {
            name,
            arity,
            qualified_name,
            registry_index: Cell::new(registry_index),
        })
    }
}

/// A primitive procedure's heap payload.
///
/// **The raw layer** (#831): outside the embedding API's promise
/// (`docs/README.md`, "Changing the embedding API"), though
/// `patina-interpreter` re-exports it. No promised signature names it. Since
/// #990 it holds only primitives: a tree-walker closure is
/// a handle over a host payload holding its lambda's shared
/// shape (#989) and its environment, read through `Heap::closure_parts`.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Procedure {
    /// Built-in primitive procedure
    Primitive {
        name: &'static str,
        arity: Arity,
        /// Pre-computed "library/name" key for PrimitiveRegistry lookup.
        /// Computed once at registration time to avoid format!() on every call.
        qualified_name: Rc<str>,
        /// Cached index into the primitive registry (opaque to this crate).
        /// Backends resolve it eagerly at install time or lazily on first
        /// call, so hot call paths dispatch by index instead of hashing the
        /// qualified name on every call.
        registry_index: Cell<Option<usize>>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Every name of up to three parts, each of up to two characters of those
    /// that matter and one that does not, has a key of its own (#979).
    #[test]
    fn no_two_libraries_have_one_key() {
        let characters = ['a', '.', '/', '|', '\\'];
        let mut parts = vec![String::new()];
        for c in characters {
            parts.push(c.to_string());
            parts.extend(characters.map(|d| format!("{c}{d}")));
        }
        let mut names = vec![Vec::new()];
        let mut last = names.clone();
        for _ in 0..3 {
            last = last
                .iter()
                .flat_map(|name: &Vec<String>| {
                    parts
                        .iter()
                        .map(move |part| [&name[..], std::slice::from_ref(part)].concat())
                })
                .collect();
            names.extend(last.iter().cloned());
        }
        assert_eq!(names.len(), 1 + 31 + 31 * 31 + 31 * 31 * 31);
        let mut keys = HashMap::new();
        for name in names {
            let key = library_key(&name);
            assert!(!key.contains('/'), "{name:?} has {key}");
            if let Some(other) = keys.insert(key, name.clone()) {
                panic!("{name:?} and {other:?} have one key");
            }
        }
    }

    #[test]
    fn a_key_is_the_parts_with_dots_between_them() {
        let key =
            |parts: &[&str]| library_key(&parts.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        assert_eq!(key(&["scheme", "base"]), "scheme.base");
        assert_eq!(key(&["srfi", "1"]), "srfi.1");
        assert_eq!(key(&["scheme.base"]), "|scheme.base|");
        assert_eq!(key(&["a/b", ""]), r"|a\x2f;b|.||");
    }
}
