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
/// (`crate::expander::library`), and those that were read wait here, behind
/// handles, which root them. All others wait in the load's registry entry,
/// which does. So the loader may collect before each [`LibraryBody::next`].
pub struct LibraryBody<'a> {
    desugarer: &'a Desugarer<'a>,
    loading: &'a Loading,
    read: Library,
}

/// What [`LibraryBody::next`] did.
pub enum LibraryStep {
    /// It read a form, and there is nothing to run yet. These are the variables
    /// that macros introduced there, by their names and marks. A form that is
    /// run before their definitions may name them. The scopes are not traced:
    /// use them before the next safe point.
    Read(Vec<(Rc<str>, ScopeSet)>),
    /// The code of a form.
    Code(CoreExpr),
    /// All forms have been run.
    End,
}

impl<'a> LibraryBody<'a> {
    /// The forms that `loading`'s entry holds, for `desugarer` to expand.
    pub fn new(desugarer: &'a Desugarer<'a>, loading: &'a Loading) -> Self {
        LibraryBody {
            desugarer,
            loading,
            read: Library::default(),
        }
    }

    /// Take the next step. The literals of the code go into `literals`, and the
    /// imports that stand among the forms to `import`, as in
    /// [`Desugarer::desugar_with_imports`].
    pub fn next<E>(
        &mut self,
        heap: &SharedHeap,
        literals: &LiteralPool,
        import: impl FnMut(&ImportSet, &Rc<Environment>) -> Result<(), E>,
        syntax_error: impl FnOnce(DesugarError) -> E,
    ) -> Result<LibraryStep, E> {
        let LibraryBody {
            desugarer, read, ..
        } = self;
        let unread = self.loading.next_form();
        if !expander::chosen() {
            let Some(form) = unread else {
                return Ok(LibraryStep::End);
            };
            let code = NoGcScope::cross(heap, [form], |cx, [form]| {
                desugarer.desugar_with_imports(form, cx, literals, import, syntax_error)
            });
            return code.map(LibraryStep::Code);
        }
        if let Some(form) = unread {
            return NoGcScope::cross(heap, [form], |cx, [form]| {
                desugarer.with_imports(import, syntax_error, |desugarer| {
                    desugarer.in_one_form(cx, literals, |cx| {
                        expander::library::read(desugarer, read, form, cx).map(LibraryStep::Read)
                    })
                })
            });
        }
        let code = NoGcScope::cross(heap, [], |cx, []| {
            desugarer.in_one_form(cx, literals, |cx| {
                expander::library::finish(desugarer, read, cx)
            })
        });
        let code = code.map_err(syntax_error)?;
        Ok(code.map_or(LibraryStep::End, LibraryStep::Code))
    }
}
