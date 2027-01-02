//! The forms of a library as its loader takes them: expanded, and then
//! compiled and run before the next.

use patina_core::{CoreExpr, Environment, LiteralPool, NoGcScope, ScopeSet, SharedHeap};
use patina_runtime::library_registry::Loading;
use std::rc::Rc;

use crate::ImportSet;
use crate::desugarer::{DesugarError, Desugarer};
use crate::expander::{self, library::Library};

/// What a loader has left to run of a library.
///
/// The new expander reads all forms before the first is finished
/// (`crate::expander::library`), so they wait here, behind handles, which root
/// them. The one in use expands one after another, and they wait in the load's
/// registry entry, which does.
pub struct LibraryBody<'a> {
    desugarer: &'a Desugarer<'a>,
    loading: &'a Loading,
    read: Option<Library>,
}

impl<'a> LibraryBody<'a> {
    /// The forms that `loading`'s entry holds, for `desugarer` to expand.
    pub fn new(desugarer: &'a Desugarer<'a>, loading: &'a Loading) -> Self {
        LibraryBody {
            desugarer,
            loading,
            read: None,
        }
    }

    /// The code of the next form, or `None` after the last. Its literals go
    /// into `literals`, and its imports to `import`, as in
    /// [`Desugarer::desugar_with_imports`]. To the new expander an `import` is
    /// no form of a library: nothing binds the name there.
    pub fn next<E>(
        &mut self,
        heap: &SharedHeap,
        literals: &LiteralPool,
        import: impl FnMut(&ImportSet, &Rc<Environment>) -> Result<(), E>,
        syntax_error: impl Fn(DesugarError) -> E,
    ) -> Result<Option<CoreExpr>, E> {
        let desugarer = self.desugarer;
        if !expander::chosen() {
            let Some(form) = self.loading.next_form() else {
                return Ok(None);
            };
            let code = NoGcScope::cross(heap, [form], |cx, [form]| {
                desugarer.desugar_with_imports(form, cx, literals, import, syntax_error)
            });
            return code.map(Some);
        }
        let library = match &mut self.read {
            Some(library) => {
                // Who did not ask for them needs none.
                library.introduced = Vec::new();
                library
            }
            unread => {
                let forms = self.loading.take_forms();
                let read = NoGcScope::cross_all(heap, &forms, |cx, forms| {
                    desugarer.in_one_form(cx, literals, |cx| {
                        expander::library::read(desugarer, forms, cx)
                    })
                });
                unread.insert(read.map_err(&syntax_error)?)
            }
        };
        let code = NoGcScope::cross(heap, [], |cx, []| {
            desugarer.in_one_form(cx, literals, |cx| {
                expander::library::finish(desugarer, library, cx)
            })
        });
        code.map_err(syntax_error)
    }

    /// The variables that macros introduced in the library, by their names and
    /// marks, if [`LibraryBody::next`] has just read all its forms. Their
    /// definitions may be in forms after the next one, which may name them. The
    /// scopes are not traced: use them before the next safe point.
    pub fn take_introduced(&mut self) -> Vec<(Rc<str>, ScopeSet)> {
        let read = self.read.as_mut();
        read.map_or_else(Vec::new, |library| std::mem::take(&mut library.introduced))
    }
}
