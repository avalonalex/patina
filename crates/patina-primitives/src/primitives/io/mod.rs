//! I/O primitives for R7RS
//!
//! This module implements R7RS I/O operations organized into submodules:
//! - Port predicates: port?, input-port?, output-port?, etc.
//! - String ports: open-input-string, open-output-string, get-output-string
//! - The current ports' converters (the ports are parameter objects, #608)
//! - EOF handling: eof-object?, eof-object
//! - Text I/O: display, write, newline, read-char, peek-char, char-ready?
//! - Binary I/O: read-u8, peek-u8, write-u8, read-bytevector, write-bytevector
//! - File I/O: open-input-file, open-output-file, file-exists?, delete-file
//! - Read: read (parse S-expressions from port)

mod binary;
pub mod datum_writer;
mod directory;
mod file;
mod ports;
mod read;
mod text_input;
mod text_output;

pub(crate) use ports::check_current_port;

use crate::registry::PrimitiveRegistry;
use crate::registry::{PrimClass, PrimitiveFn};
use patina_runtime::Arity;

// =============================================================================
// Registration
// =============================================================================

pub(super) fn register(registry: &mut PrimitiveRegistry) {
    // Port predicates
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "port?",
        Arity::Exact(1),
        "Returns #t if obj is a port.",
        ports::port_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "input-port?",
        Arity::Exact(1),
        "Returns #t if obj is an input port.",
        ports::input_port_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "output-port?",
        Arity::Exact(1),
        "Returns #t if obj is an output port.",
        ports::output_port_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "textual-port?",
        Arity::Exact(1),
        "Returns #t if obj is a textual port.",
        ports::textual_port_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "binary-port?",
        Arity::Exact(1),
        "Returns #t if obj is a binary port.",
        ports::binary_port_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "input-port-open?",
        Arity::Exact(1),
        "Returns #t if port is an open input port.",
        ports::input_port_open_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "output-port-open?",
        Arity::Exact(1),
        "Returns #t if port is an open output port.",
        ports::output_port_open_p,
    ));

    // String ports
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "open-input-string",
        Arity::Exact(1),
        "Create an input port from a string.",
        ports::open_input_string,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "open-output-string",
        Arity::Exact(0),
        "Create an output port that accumulates to a string.",
        ports::open_output_string,
    ));

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "get-output-string",
            Arity::Exact(1),
            "Get the accumulated string from an output string port.",
            ports::get_output_string,
        )
        .sized(),
    );

    // Bytevector ports
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "open-input-bytevector",
        Arity::Exact(1),
        "Create an input port from a bytevector.",
        ports::open_input_bytevector,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "open-output-bytevector",
        Arity::Exact(0),
        "Create an output port that accumulates to a bytevector.",
        ports::open_output_bytevector,
    ));

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "get-output-bytevector",
            Arity::Exact(1),
            "Get the accumulated bytevector from an output bytevector port.",
            ports::get_output_bytevector,
        )
        .sized(),
    );

    // The current ports' converters. The ports are parameter objects, made
    // once per heap (`Heap::standard_port_parameters`, #608); the three
    // stand where the three procedures stood, so no later primitive's index
    // moves. A shift of one moved `string-ports`' cycles by about 1% with
    // the same instructions.
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "%input-port-converter",
        Arity::Exact(1),
        "current-input-port's converter: its argument, if an input port.",
        ports::input_port_converter,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "%output-port-converter",
        Arity::Exact(1),
        "current-output-port's converter: its argument, if an output port.",
        ports::output_port_converter,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "%error-port-converter",
        Arity::Exact(1),
        "current-error-port's converter: its argument, if an output port.",
        ports::error_port_converter,
    ));

    // Port operations
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "close-port",
        Arity::Exact(1),
        "Close a port.",
        ports::close_port,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "close-input-port",
        Arity::Exact(1),
        "Close an input port.",
        ports::close_input_port,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "close-output-port",
        Arity::Exact(1),
        "Close an output port.",
        ports::close_output_port,
    ));

    registry.register(PrimitiveFn::new_higher_order(
        "scheme.base",
        "call-with-port",
        Arity::Exact(2),
        "Calls proc with port, then closes the port.",
        ports::call_with_port,
    ));

    // EOF handling
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "eof-object?",
        Arity::Exact(1),
        "Returns #t if obj is the EOF object.",
        ports::eof_object_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "eof-object",
        Arity::Exact(0),
        "Returns an EOF object.",
        ports::eof_object,
    ));

    // Text output
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "display",
            Arity::Range(1, 2),
            "Writes obj to the textual output port in a human-readable format.",
            text_output::display,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "write",
            Arity::Range(1, 2),
            "Writes obj to the textual output port in a machine-readable format.",
            text_output::write,
        )
        .sized(),
    );

    // (scheme write) library procedures
    // display and write are also exported from (scheme write)
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.write",
            "display",
            Arity::Range(1, 2),
            "Writes obj to the textual output port in a human-readable format.",
            text_output::display,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.write",
            "write",
            Arity::Range(1, 2),
            "Writes obj to the textual output port in a machine-readable format.",
            text_output::write,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.write",
            "write-shared",
            Arity::Range(1, 2),
            "Writes obj with datum labels for all shared structures.",
            text_output::write_shared,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.write",
            "write-simple",
            Arity::Range(1, 2),
            "Writes obj without datum labels (may loop on circular structures).",
            text_output::write_simple,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "newline",
            Arity::Range(0, 1),
            "Writes a newline to the textual output port.",
            text_output::newline,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "write-char",
            Arity::Range(1, 2),
            "Writes a character to the textual output port.",
            text_output::write_char,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "write-string",
            Arity::Range(1, 4),
            "Writes a string to the textual output port.",
            text_output::write_string,
        )
        .sized(),
    );

    // Text input. A read may wait for its input, which `Transfer` says
    // (`ports::before_reading`); `char-ready?` and `u8-ready?` do not.
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read-char",
            Arity::Range(0, 1),
            "Reads a single character from the input port.",
            text_input::read_char,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "peek-char",
            Arity::Range(0, 1),
            "Peeks at the next character without consuming it.",
            text_input::peek_char,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "char-ready?",
        Arity::Range(0, 1),
        "Returns #t if a character is ready to be read.",
        text_input::char_ready_p,
    ));

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read-line",
            // 0..=2: the optional second argument is chibi's max-chars
            // extension — see the note on `text_input::read_line`.
            Arity::Range(0, 2),
            "Reads a line from the input port.",
            text_input::read_line,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read-string",
            Arity::Range(1, 2),
            "Reads k characters from the input port.",
            text_input::read_string,
        )
        .with_class(PrimClass::Transfer),
    );

    // Binary I/O
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read-u8",
            Arity::Range(0, 1),
            "Reads a single byte from a binary input port.",
            binary::read_u8,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "peek-u8",
            Arity::Range(0, 1),
            "Peeks at the next byte without consuming it.",
            binary::peek_u8,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "u8-ready?",
        Arity::Range(0, 1),
        "Returns #t if a byte is ready to be read.",
        binary::u8_ready_p,
    ));

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "write-u8",
            Arity::Range(1, 2),
            "Writes a byte to a binary output port.",
            binary::write_u8,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read-bytevector",
            Arity::Range(1, 2),
            "Reads up to k bytes from a binary input port.",
            binary::read_bytevector,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read-bytevector!",
            Arity::Range(1, 4),
            "Reads into an existing bytevector from a binary input port.",
            binary::read_bytevector_bang,
        )
        .with_class(PrimClass::Transfer),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "write-bytevector",
            Arity::Range(1, 4),
            "Writes a bytevector to a binary output port.",
            binary::write_bytevector,
        )
        .sized(),
    );

    // Read (S-expression parsing) - in (scheme base)
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "read",
            Arity::Range(0, 1),
            "Reads a Scheme expression from the input port.",
            read::read,
        )
        .with_class(PrimClass::Transfer),
    );

    // (scheme read) library - re-exports read
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.read",
            "read",
            Arity::Range(0, 1),
            "Reads a Scheme expression from the input port.",
            read::read,
        )
        .with_class(PrimClass::Transfer),
    );

    // File I/O operations (scheme file library). Resumable, so that an open
    // that ran out of descriptors collects at its call and tries again
    // (`file.rs`, #607).
    registry.register(PrimitiveFn::new_resumable(
        "scheme.file",
        "open-input-file",
        Arity::Exact(1),
        "Opens a file for reading and returns an input port.",
        file::open_input_file,
        file::open_input_file_again,
    ));

    registry.register(PrimitiveFn::new_resumable(
        "scheme.file",
        "open-output-file",
        Arity::Exact(1),
        "Opens a file for writing and returns an output port.",
        file::open_output_file,
        file::open_output_file_again,
    ));

    registry.register(PrimitiveFn::new_resumable(
        "scheme.file",
        "open-binary-input-file",
        Arity::Exact(1),
        "Opens a binary file for reading and returns an input port.",
        file::open_binary_input_file,
        file::open_binary_input_file_again,
    ));

    registry.register(PrimitiveFn::new_resumable(
        "scheme.file",
        "open-binary-output-file",
        Arity::Exact(1),
        "Opens a binary file for writing and returns an output port.",
        file::open_binary_output_file,
        file::open_binary_output_file_again,
    ));

    // Flush is in scheme base
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "flush-output-port",
        Arity::Range(0, 1),
        "Flushes the output port buffer.",
        ports::flush_output_port,
    ));

    // File utilities (scheme file library)
    registry.register(PrimitiveFn::new_cx(
        "scheme.file",
        "file-exists?",
        Arity::Exact(1),
        "Returns #t if the file exists.",
        file::file_exists_p,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.file",
        "delete-file",
        Arity::Exact(1),
        "Deletes the specified file.",
        file::delete_file,
    ));

    // Directories. Named and shaped after `(chibi filesystem)`, which is what
    // the ecosystem imports; `test-lib/chibi/filesystem.sld`'s `patina` branch is
    // the only consumer today.
    for (name, arity, doc, f) in [
        (
            "directory-files",
            Arity::Exact(1),
            "Returns the entry names in a directory, including \".\" and \"..\".",
            directory::directory_files as crate::registry::CxHandler,
        ),
        (
            "create-directory",
            Arity::Range(1, 2),
            "Creates a directory. The optional mode is accepted and ignored.",
            directory::create_directory,
        ),
        (
            "delete-directory",
            Arity::Exact(1),
            "Removes an empty directory.",
            directory::delete_directory,
        ),
        (
            "current-directory",
            Arity::Exact(0),
            "Returns the current working directory.",
            directory::current_directory,
        ),
        (
            "change-directory",
            Arity::Exact(1),
            "Sets the current working directory.",
            directory::change_directory,
        ),
        (
            "file-directory?",
            Arity::Exact(1),
            "Returns #t if the path is a directory.",
            directory::file_directory_p,
        ),
        (
            "file-regular?",
            Arity::Exact(1),
            "Returns #t if the path is a regular file.",
            directory::file_regular_p,
        ),
    ] {
        registry.register(PrimitiveFn::new_cx("scheme.file", name, arity, doc, f));
    }

    // Higher-order file operations: `(patina internal io)`'s, which
    // `(scheme file)` replaces with Scheme versions. Resumable, so that an
    // open collects and retries, and the procedure runs as a call the
    // machine makes.
    registry.register(PrimitiveFn::new_resumable(
        "scheme.file",
        "call-with-input-file",
        Arity::Exact(2),
        "Opens file for reading, calls proc with port, closes port.",
        file::call_with_input_file,
        file::call_with_input_file_resume,
    ));

    registry.register(PrimitiveFn::new_resumable(
        "scheme.file",
        "call-with-output-file",
        Arity::Exact(2),
        "Opens file for writing, calls proc with port, closes port.",
        file::call_with_output_file,
        file::call_with_output_file_resume,
    ));

    // `with-input-from-file` and `with-output-to-file` are deliberately not
    // here: they are Scheme, in `lib/scheme/file/redirect.scm`. As primitives
    // they re-entered the VM to run the thunk, and a `call/cc` out of that
    // thunk crashed it.
}

// =============================================================================
// Tests
// =============================================================================
