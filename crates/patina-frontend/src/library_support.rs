//! Scheme Library Support
//!
//! This module provides library loading support for Scheme interpreters.
//! It implements the SchemeLibraryLoader which parses .sld files.
//!
//! The loader is stateless and only handles parsing. The evaluator handles
//! import resolution and evaluation, eliminating the need for circular references.

use crate::{BodyElement, LibraryDefinition, ParseError};
use patina_core::{
    CoreForm, Environment, FileSystem, NoGcScope, ScopeSet, SharedHeap, SpineEnd, TaggedValue,
    Value,
};
use patina_runtime::library_loader::{
    EvaluatingLibraryLoader, ExportSpec, ImportSet, ParsedLibrary,
};
use patina_runtime::library_registry::{LibraryError, find_library_file_in};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Result of parsing a single library declaration.
/// Contains the exports, imports, and body elements from the declaration.
type ParsedDeclaration = (Vec<ExportSpec>, Vec<ImportSet>, Vec<BodyElement>);

/// Loader for libraries defined in .sld files
///
/// This loader parses .sld files but delegates evaluation to the evaluator.
/// This stateless design eliminates the unsafe circular reference that
/// previously caused segfaults.
///
/// The loader:
/// 1. Finds the .sld file for a library name
/// 2. Parses the define-library form
/// 3. Returns ParsedLibrary for the evaluator to process
///
/// Example .sld file:
/// ```scheme
/// (define-library (mylib utils)
///   (import (scheme base))
///   (export double triple)
///   (begin
///     (define (double x) (* x 2))
///     (define (triple x) (* x 3))))
/// ```
pub struct SchemeLibraryLoader {
    fs: Arc<dyn FileSystem>,
}

impl SchemeLibraryLoader {
    /// Create a new Scheme library loader with the given filesystem.
    pub fn new(fs: Arc<dyn FileSystem>) -> Self {
        Self { fs }
    }
}

/// Is `tv`, a top-level form to be evaluated in `env`, an inline
/// `(define-library ...)` or R6RS `(library ...)`?
///
/// Used by the backends to route a top-level inline library definition (in a
/// script or the REPL) to the library loader instead of the desugarer.
///
/// Decided by what the head is bound to, never by its spelling alone (#610).
/// No library binds either name, so the form defines a library only while its
/// head has no binding in `env`. A program that defines, imports or
/// `define-syntax`es either name has the form called or expanded instead, as
/// chibi and Gauche do and as Patina did everywhere but the top level, where
/// the spelling claimed it first. Whether an R6RS library may be read is the
/// loader's to say.
pub fn is_define_library_form(tv: TaggedValue, env: &Environment, heap: &SharedHeap) -> bool {
    matches!(
        top_level_head(tv, env, heap),
        Some((name, None)) if matches!(&*name, "define-library" | "library")
    )
}

/// The import sets of `tv`, a top-level form to be evaluated in `env`, when
/// it is a bare `(import set ...)` that a backend loads outside the
/// desugarer, so that the libraries it loads collect as they load (#677);
/// `None` for any other form.
///
/// Decided by the binding of the head, the core-syntax marker for `import`,
/// never by its spelling, as `define-library` is ([`is_define_library_form`],
/// #610): an `import` under another name is one, and a program's own binding
/// of the name is not. Only a well-formed one: a form with no sets, or with a
/// set that does not parse, answers `None` too, and the desugarer handles it
/// as it always has, loading the sets before the bad one and then reporting
/// that one. An `import` met inside a form, a `begin`'s or a macro's, stays
/// the desugarer's (point C of `PRD/GC_PRD.md` §11.3).
pub fn top_level_import_sets(
    tv: TaggedValue,
    env: &Environment,
    shared: &SharedHeap,
) -> Option<Vec<ImportSet>> {
    let (_, binding) = top_level_head(tv, env, shared)?;
    let sets = {
        let heap = shared.borrow();
        if heap.get_core_syntax(binding?) != Some(CoreForm::Import) {
            return None;
        }
        let (_, rest) = heap.try_pair(tv)?;
        match heap.spine(rest) {
            (sets, SpineEnd::Null) if !sets.is_empty() => sets,
            _ => return None,
        }
    };
    NoGcScope::cross_all(shared, &sets, |cx, sets| {
        sets.iter()
            .map(|&set| LibraryDefinition::parse_import_set_tagged(set, cx).ok())
            .collect()
    })
}

/// The name at the head of the top-level form `tv`, and what it is bound to
/// in `env`, `None` for nothing.
///
/// This is the one place a backend asks what a top-level form's head means
/// before the desugarer does: `define-library` (#610) and a bare `import`
/// (#677) are recognized here, by the same rule. A head that is not a name
/// answers `None`, and the form goes to the desugarer.
fn top_level_head(
    tv: TaggedValue,
    env: &Environment,
    heap: &SharedHeap,
) -> Option<(Rc<str>, Option<TaggedValue>)> {
    let (name, scopes) = {
        let heap = heap.borrow();
        let (head, _) = heap.try_pair(tv)?;
        match heap.get_symbol_name(head) {
            Some(name) => (Rc::from(name), ScopeSet::new()),
            None => heap.get_identifier_data_any(head)?,
        }
    };
    let binding = env.get_with_scopes(heap, &name, &scopes);
    Some((name, binding))
}

/// Error label for a `define-library` form that has no backing file.
const INLINE_SOURCE_LABEL: &str = "<inline define-library>";

/// What a read the loader made reports: [`LibraryError::OutOfDescriptors`]
/// where it ran out of file descriptors, which the backend may collect for
/// and parse again (#783), and [`LibraryError::IoError`] for any other
/// failure, each with `message`.
fn read_error(error: &std::io::Error, message: String) -> LibraryError {
    if patina_core::port::out_of_descriptors(error) {
        LibraryError::OutOfDescriptors(message)
    } else {
        LibraryError::IoError(message)
    }
}

/// A file that a library includes twice, or that includes itself: the library is
/// wrong, and not the file.
fn included_twice(form: &str, included: &Path, library: &Path) -> LibraryError {
    let message = format!(
        "Circular {form} detected: {} already included",
        included.display()
    );
    malformed(library, patina_runtime::DiagnosticKind::Load, message)
}

/// A library file, or a form, that can be read but is no library Patina can
/// load: no read error.
fn malformed(file: &Path, kind: patina_runtime::DiagnosticKind, message: String) -> LibraryError {
    let file = file.display().to_string();
    LibraryError::ProcessingError {
        diagnostic: Box::new(patina_runtime::Diagnostic::new(kind, &message).at_path(&file)),
        file,
        message,
        location: None,
    }
}

impl SchemeLibraryLoader {
    /// Parse an inline `(define-library ...)` form into a `ParsedLibrary`.
    ///
    /// This is the file-less twin of the `.sld` path: the form is already a
    /// datum on `heap`, and `include`/`include-library-declarations` paths
    /// resolve against `base_dir` (the running script's directory, or the
    /// current directory at the REPL) instead of an `.sld` file's directory.
    pub fn parse_inline_form(
        &self,
        lib_form: TaggedValue,
        base_dir: &Path,
        heap: &SharedHeap,
        can_load_library: &dyn Fn(&[String]) -> bool,
    ) -> Result<ParsedLibrary, LibraryError> {
        let lib_def = NoGcScope::cross(heap, [lib_form], |cx, [lib_form]| {
            LibraryDefinition::from_tagged_with_library_checker(lib_form, cx, can_load_library)
        })
        .map_err(|e| Self::library_error_from_parse(Path::new(INLINE_SOURCE_LABEL), "", e))?;
        self.resolve_definition(lib_def, base_dir, None, heap)
    }

    /// Attribute a failure to parse a `define-library` form to the file it
    /// came from, prefixing the message with `context`.
    ///
    /// Every `LibraryDefinition::from_tagged*` call site goes through here, so
    /// the one variant that must *not* be flattened into a parse error keeps
    /// its identity in one place: `include-shared` says the library is a
    /// compiled shared object, which is a scope limit rather than a defect,
    /// and Track L's harness reads it as such. Everything else keeps the
    /// existing wording, which is what `context` is for — the
    /// `include-library-declarations` path prefixes its own.
    fn library_error_from_parse(file: &Path, context: &str, e: ParseError) -> LibraryError {
        match e {
            ParseError::NativeExtensionRequired(extension) => {
                let file = file.display().to_string();
                LibraryError::NativeExtensionRequired { file, extension }
            }
            other => malformed(
                file,
                patina_runtime::DiagnosticKind::Parse,
                format!("{context}{other}"),
            ),
        }
    }

    /// Resolve a parsed definition's body elements against `base_dir` and
    /// package the result — the shared tail of the `.sld` and inline paths.
    ///
    /// `source` is the `.sld` file when there is one: it seeds include-cycle
    /// detection (a file must not include itself), labels include errors, and
    /// is recorded on the resulting `ParsedLibrary`.
    fn resolve_definition(
        &self,
        lib_def: LibraryDefinition,
        base_dir: &Path,
        source: Option<PathBuf>,
        heap: &SharedHeap,
    ) -> Result<ParsedLibrary, LibraryError> {
        let mut included_files = HashSet::new();
        if let Some(path) = &source
            && let Ok(canonical) = self.fs.canonicalize(path)
        {
            included_files.insert(canonical);
        }

        let source_file = source
            .clone()
            .unwrap_or_else(|| PathBuf::from(INLINE_SOURCE_LABEL));

        let mut exports = lib_def.exports;
        let mut imports = lib_def.imports;
        let mut body = Vec::new();

        self.resolve_body_elements(
            &lib_def.body_elements,
            base_dir,
            &mut included_files,
            &source_file,
            &mut exports,
            &mut imports,
            &mut body,
            heap,
        )?;

        Ok(ParsedLibrary::new(
            lib_def.name,
            imports,
            body,
            heap,
            exports,
            source,
        ))
    }

    /// Find the library file for a library name.
    ///
    /// This is the resolver every actual library load goes through; see
    /// [`find_library_file_in`], which it shares with `LibraryRegistry`.
    fn find_sld_file(&self, name: &[String], search_paths: &[PathBuf]) -> Option<PathBuf> {
        find_library_file_in(self.fs.as_ref(), name, search_paths)
    }

    /// Parse a .sld file into a ParsedLibrary with a library availability checker.
    ///
    /// This method creates a fresh heap for parsing. Use `parse_sld_file_with_heap_and_checker`
    /// to provide a shared heap for TaggedValue compatibility with the global environment.
    ///
    /// **A fresh heap has no backend identity.** Since the feature registry
    /// `cond-expand` reads lives on the heap (`patina_core::Heap::features`), a
    /// `.sld` parsed here sees only the default features — so a declaration
    /// `(cond-expand (patina-vm …) (else …))` silently takes `else` while the
    /// same file's `begin` body, parsed with the interpreter's heap, takes the
    /// other branch. Nothing in the shipped backends reaches this today; the
    /// assertion below is what keeps it that way, because the failure has no
    /// symptom at the point of the mistake.
    fn parse_sld_file_with_checker(
        &self,
        name: &[String],
        path: PathBuf,
        can_load_library: &dyn Fn(&[String]) -> bool,
    ) -> Result<ParsedLibrary, LibraryError> {
        let heap = patina_core::new_shared_heap();
        debug_assert!(
            !heap.borrow().features().has_feature("patina-vm")
                && !heap.borrow().features().has_feature("patina-tree-walker"),
            "a fresh heap should carry no backend identity; if it does, this \
             method is no longer the odd one out and should take the caller's heap"
        );
        self.parse_sld_file_with_heap_and_checker(name, path, &heap, can_load_library)
    }

    /// Parse a .sld file into a ParsedLibrary with a shared heap and library checker.
    ///
    /// Uses the provided heap so that body TaggedValues are allocated on the same
    /// heap as the global environment, eliminating cross-heap conversion overhead.
    fn parse_sld_file_with_heap_and_checker(
        &self,
        name: &[String],
        path: PathBuf,
        heap: &SharedHeap,
        can_load_library: &dyn Fn(&[String]) -> bool,
    ) -> Result<ParsedLibrary, LibraryError> {
        // Read the file
        let content = self
            .fs
            .read_to_string(&path)
            .map_err(|e| read_error(&e, format!("Failed to read {}: {}", path.display(), e)))?;

        // Parse the .sld header directly as TaggedValue on the shared heap
        let mut parser = crate::Parser::new_program(&content, &path.display().to_string(), false)
            .map_err(|e| LibraryError::ParseError {
            file: path.display().to_string(),
            message: e.format_in_source(&path.display().to_string(), &content),
        })?;

        let lib_def = NoGcScope::with_cx(heap, |cx| {
            let read = parser.parse(cx).and_then(|form| {
                // The file is its `define-library` form, so nothing should
                // follow; read on anyway, so that a file cut short after the
                // form — inside a datum the loader would otherwise never
                // look at — is reported rather than loaded as if it were
                // whole.
                parser.skip_rest(cx)?;
                Ok(form)
            });
            let lib_form = read.map_err(|e| LibraryError::ParseError {
                file: path.display().to_string(),
                message: e.format_in_source(&path.display().to_string(), &content),
            })?;
            // Parse the define-library form into structured data with
            // library checker
            LibraryDefinition::from_tagged_with_library_checker(lib_form, cx, can_load_library)
                .map_err(|e| Self::library_error_from_parse(&path, "", e))
        })?;

        // Verify the library name matches
        if lib_def.name != name {
            let message = format!(
                "Library name mismatch: expected ({}), got ({})",
                name.join(" "),
                lib_def.name.join(" ")
            );
            let kind = patina_runtime::DiagnosticKind::Parse;
            return Err(malformed(&path, kind, message));
        }

        // Includes resolve against the directory containing the .sld file.
        let sld_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        self.resolve_definition(lib_def, &sld_dir, Some(path), heap)
    }

    /// Resolve body elements by expanding includes into actual expressions.
    ///
    /// R7RS §5.6.1: The expressions from all `begin`, `include` and `include-ci`
    /// library declarations are expanded in that environment in the order in which
    /// they occur in the library.
    ///
    /// `include-library-declarations` splices entire library declarations (export,
    /// import, begin, include, etc.) from external files.
    ///
    /// Body expressions are collected as TaggedValues on the provided heap.
    /// Begin bodies and included files are parsed directly as TaggedValues
    /// on the shared heap.
    #[allow(clippy::too_many_arguments)]
    fn resolve_body_elements(
        &self,
        elements: &[BodyElement],
        sld_dir: &Path,
        included_files: &mut HashSet<PathBuf>,
        source_file: &Path,
        exports: &mut Vec<ExportSpec>,
        imports: &mut Vec<ImportSet>,
        body: &mut Vec<TaggedValue>,
        heap: &SharedHeap,
    ) -> Result<(), LibraryError> {
        for element in elements {
            match element {
                BodyElement::Begin(exprs) => {
                    // Begin bodies are already TaggedValues on the shared heap
                    // (converted during library definition parsing).
                    body.extend(exprs);
                }
                BodyElement::Include {
                    paths,
                    case_insensitive,
                } => {
                    for include_path in paths {
                        let file_path = sld_dir.join(include_path);

                        // Check file exists
                        if !self.fs.file_exists(&file_path) {
                            return Err(LibraryError::IoError(format!(
                                "Include file not found: {} (from {})",
                                file_path.display(),
                                source_file.display()
                            )));
                        }

                        // Cycle detection using canonical paths
                        let canonical = self.fs.canonicalize(&file_path).map_err(|e| {
                            read_error(
                                &e,
                                format!("Failed to resolve path {}: {}", file_path.display(), e),
                            )
                        })?;

                        if !included_files.insert(canonical.clone()) {
                            return Err(included_twice("include", &file_path, source_file));
                        }

                        // Parse included file directly as TaggedValues on shared heap
                        let exprs = self.parse_included_file_tagged(
                            &file_path,
                            *case_insensitive,
                            source_file,
                            heap,
                        )?;
                        body.extend(exprs);
                    }
                }
                BodyElement::IncludeLibraryDeclarations { paths } => {
                    for include_path in paths {
                        let file_path = sld_dir.join(include_path);

                        // Check file exists
                        if !self.fs.file_exists(&file_path) {
                            return Err(LibraryError::IoError(format!(
                                "Include-library-declarations file not found: {} (from {})",
                                file_path.display(),
                                source_file.display()
                            )));
                        }

                        // Cycle detection using canonical paths
                        let canonical = self.fs.canonicalize(&file_path).map_err(|e| {
                            read_error(
                                &e,
                                format!("Failed to resolve path {}: {}", file_path.display(), e),
                            )
                        })?;

                        if !included_files.insert(canonical.clone()) {
                            return Err(included_twice(
                                "include-library-declarations",
                                &file_path,
                                source_file,
                            ));
                        }

                        // Parse included declarations and process them recursively
                        self.parse_library_declarations_file(
                            &file_path,
                            sld_dir,
                            included_files,
                            source_file,
                            exports,
                            imports,
                            body,
                            heap,
                        )?;
                    }
                }
            }
        }

        Ok(())
    }

    /// Parse an included library declarations file and splice its declarations.
    ///
    /// R7RS §5.6.1: `include-library-declarations` includes library declarations
    /// (export, import, begin, include, cond-expand, etc.) from external files.
    #[allow(clippy::too_many_arguments)]
    fn parse_library_declarations_file(
        &self,
        path: &Path,
        sld_dir: &Path,
        included_files: &mut HashSet<PathBuf>,
        source_file: &Path,
        exports: &mut Vec<ExportSpec>,
        imports: &mut Vec<ImportSet>,
        body: &mut Vec<TaggedValue>,
        heap: &SharedHeap,
    ) -> Result<(), LibraryError> {
        let content = self.fs.read_to_string(path).map_err(|e| {
            read_error(
                &e,
                format!(
                    "Failed to read include-library-declarations file {}: {} (from {})",
                    path.display(),
                    e,
                    source_file.display()
                ),
            )
        })?;

        // Parse all expressions directly as TaggedValues on the shared heap
        let mut parser = crate::Parser::new_program(&content, &path.display().to_string(), false)
            .map_err(|e| LibraryError::ParseError {
            file: path.display().to_string(),
            message: e.format_in_source(&path.display().to_string(), &content),
        })?;

        let declarations =
            Self::parse_all_words(&mut parser, heap).map_err(|e| LibraryError::ParseError {
                file: path.display().to_string(),
                message: e.format_in_source(&path.display().to_string(), &content),
            })?;

        // Parse each declaration using LibraryDefinition's parsing logic
        for decl in &declarations {
            let (decl_exports, decl_imports, decl_body) =
                Self::parse_single_declaration(*decl, path, heap)?;

            exports.extend(decl_exports);
            imports.extend(decl_imports);

            // Recursively resolve any body elements (which might contain more includes)
            self.resolve_body_elements(
                &decl_body,
                sld_dir,
                included_files,
                path,
                exports,
                imports,
                body,
                heap,
            )?;
        }

        Ok(())
    }

    /// Parse a single library declaration.
    ///
    /// Returns (exports, imports, body_elements) for the declaration.
    fn parse_single_declaration(
        tv: TaggedValue,
        source_file: &Path,
        heap: &SharedHeap,
    ) -> Result<ParsedDeclaration, LibraryError> {
        use crate::ExportSpec as FrontendExportSpec;

        let lib_def = NoGcScope::cross(heap, [tv], |cx, [decl]| {
            // Build a dummy (define-library (temp) <decl>) wrapper
            let define_library_sym = cx.intern_symbol("define-library");
            let temp_sym = cx.intern_symbol("temp");
            let temp_name = cx.list_from_iter([temp_sym]);
            let dummy_lib = cx.list_from_iter([define_library_sym, temp_name, decl]);
            LibraryDefinition::from_tagged(dummy_lib, cx)
        })
        .map_err(|e| {
            Self::library_error_from_parse(source_file, "Invalid library declaration: ", e)
        })?;

        // Convert frontend types to runtime types
        let mut exports = Vec::new();
        let mut imports = Vec::new();
        for exp in lib_def.exports {
            exports.push(match exp {
                FrontendExportSpec::Identifier(name) => ExportSpec::Identifier(name),
                FrontendExportSpec::Rename { internal, external } => {
                    ExportSpec::Rename { internal, external }
                }
            });
        }
        for imp in lib_def.imports {
            imports.push(Self::convert_import_set(imp));
        }

        Ok((exports, imports, lib_def.body_elements))
    }

    /// Convert frontend ImportSet to runtime ImportSet
    fn convert_import_set(imp: crate::ImportSet) -> ImportSet {
        use crate::ImportSet as FrontendImportSet;

        match imp {
            FrontendImportSet::Library(name) => ImportSet::Library(name),
            FrontendImportSet::Only {
                import_set,
                identifiers,
            } => ImportSet::Only {
                import_set: Box::new(Self::convert_import_set(*import_set)),
                identifiers,
            },
            FrontendImportSet::Except {
                import_set,
                identifiers,
            } => ImportSet::Except {
                import_set: Box::new(Self::convert_import_set(*import_set)),
                identifiers,
            },
            FrontendImportSet::Prefix { import_set, prefix } => ImportSet::Prefix {
                import_set: Box::new(Self::convert_import_set(*import_set)),
                prefix,
            },
            FrontendImportSet::Rename {
                import_set,
                renames,
            } => ImportSet::Rename {
                import_set: Box::new(Self::convert_import_set(*import_set)),
                renames,
            },
        }
    }

    /// Parse an included file directly as TaggedValues on the shared heap.
    ///
    /// Included files (binding.scm, conditionals.scm, etc.) are parsed directly
    /// as TaggedValues on the shared heap.
    fn parse_included_file_tagged(
        &self,
        path: &Path,
        case_insensitive: bool,
        source_file: &Path,
        heap: &SharedHeap,
    ) -> Result<Vec<TaggedValue>, LibraryError> {
        let content = self.fs.read_to_string(path).map_err(|e| {
            read_error(
                &e,
                format!(
                    "Failed to read include file {}: {} (from {})",
                    path.display(),
                    e,
                    source_file.display()
                ),
            )
        })?;

        // Create parser with shared heap — TaggedValues go directly on global heap
        let mut parser =
            crate::Parser::new_program(&content, &path.display().to_string(), case_insensitive)
                .map_err(|e| LibraryError::ParseError {
                    file: path.display().to_string(),
                    message: e.format_in_source(&path.display().to_string(), &content),
                })?;

        Self::parse_all_words(&mut parser, heap).map_err(|e| LibraryError::ParseError {
            file: path.display().to_string(),
            message: e.format_in_source(&path.display().to_string(), &content),
        })
    }

    /// Read every datum left in `parser` into `heap`, as words: the loader
    /// works in words until it takes a context (#704).
    fn parse_all_words(
        parser: &mut crate::Parser,
        heap: &SharedHeap,
    ) -> Result<Vec<TaggedValue>, crate::ParseError> {
        NoGcScope::with_cx(heap, |cx| {
            let data = parser.parse_all(cx)?;
            Ok(data.into_iter().map(Value::tagged).collect())
        })
    }
}

impl EvaluatingLibraryLoader for SchemeLibraryLoader {
    fn parse(
        &self,
        name: &[String],
        search_paths: &[PathBuf],
    ) -> Result<ParsedLibrary, LibraryError> {
        // Find the .sld file
        let path = self
            .find_sld_file(name, search_paths)
            .ok_or_else(|| LibraryError::not_found_in(name, search_paths))?;

        // Parse it with no library checker
        self.parse_sld_file_with_checker(name, path, &|_| false)
    }

    fn can_load(&self, name: &[String]) -> bool {
        // Without search paths, we can't verify if the file exists
        // Return true optimistically - actual check happens in can_load_with_paths
        !name.is_empty()
    }

    fn can_load_with_paths(&self, name: &[String], search_paths: &[PathBuf]) -> bool {
        // Check if the .sld file actually exists
        self.find_sld_file(name, search_paths).is_some()
    }

    fn parse_with_library_checker(
        &self,
        name: &[String],
        search_paths: &[PathBuf],
        can_load_library: &dyn Fn(&[String]) -> bool,
    ) -> Result<ParsedLibrary, LibraryError> {
        // Find the .sld file
        let path = self
            .find_sld_file(name, search_paths)
            .ok_or_else(|| LibraryError::not_found_in(name, search_paths))?;

        // Parse it with the library checker
        self.parse_sld_file_with_checker(name, path, can_load_library)
    }

    fn parse_with_heap_and_library_checker(
        &self,
        name: &[String],
        search_paths: &[PathBuf],
        heap: &SharedHeap,
        can_load_library: &dyn Fn(&[String]) -> bool,
    ) -> Result<ParsedLibrary, LibraryError> {
        // Find the .sld file
        let path = self
            .find_sld_file(name, search_paths)
            .ok_or_else(|| LibraryError::not_found_in(name, search_paths))?;

        // Parse it with the shared heap and library checker
        self.parse_sld_file_with_heap_and_checker(name, path, heap, can_load_library)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Parser;

    /// The import sets `top_level_import_sets` finds in `source`'s one form,
    /// as the library names they import, in an environment that binds
    /// `bindings` to the `import` marker and `fixnum` to a number.
    fn hoisted(source: &str, bindings: &[&str], fixnum: Option<&str>) -> Option<Vec<String>> {
        let heap = patina_core::new_shared_heap();
        let env = Environment::with_heap(&heap);
        let marker = heap.borrow().core_syntax(CoreForm::Import);
        for name in bindings {
            env.define(&heap, *name, marker);
        }
        if let Some(name) = fixnum {
            env.define(&heap, name, TaggedValue::fixnum(1));
        }
        let form = NoGcScope::with_cx(&heap, |cx| {
            let mut parser = Parser::new(source)?;
            Ok::<_, crate::ParseError>(parser.parse_all(cx)?[0].tagged())
        })
        .expect("the form reads");
        let sets = top_level_import_sets(form, &env, &heap)?;
        Some(
            sets.iter()
                .map(|set| set.library_name().join(" "))
                .collect(),
        )
    }

    /// A bare, well-formed `import`, under its own name or another bound to
    /// its marker (#677).
    #[test]
    fn a_bare_import_is_hoisted() {
        let both = Some(vec!["scheme base".to_string(), "srfi 1".to_string()]);
        let source = "(import (scheme base) (only (srfi 1) iota))";
        assert_eq!(hoisted(source, &["import"], None), both);
        let renamed = "(imp (scheme base) (only (srfi 1) iota))";
        assert_eq!(hoisted(renamed, &["imp"], None), both);
    }

    /// Everything else goes to the desugarer, which handles it as it always
    /// has: an `import` with no sets or a set that does not parse, an
    /// improper one, one inside a form, and a head not bound to the marker.
    #[test]
    fn anything_else_is_left_to_the_desugarer() {
        for source in [
            "(import)",
            "(import (scheme base) 5)",
            "(import (scheme base) . 5)",
            "(begin (import (scheme base)))",
        ] {
            assert_eq!(hoisted(source, &["import"], None), None, "{source}");
        }
        let source = "(import (scheme base))";
        assert_eq!(hoisted(source, &[], None), None, "unbound");
        assert_eq!(hoisted(source, &[], Some("import")), None, "a number");
    }

    #[test]
    fn test_find_sld_file_conversion() {
        // We can't easily test find_sld_file without an evaluator,
        // but we can document the expected path conversions:
        //
        // (scheme base) → scheme/base.sld
        // (mylib) → mylib.sld
        // (mylib utils) → mylib/utils.sld
        // (srfi 1) → srfi/1.sld
    }
}
