//! `qa lint-doc <file>`: prints every problem in a test document with its line number.

use std::fmt::Write as _;
use std::path::Path;

/// What `qa lint-doc` prints, and whether the document is good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintOutput {
    /// Ready to print.
    pub text: String,
    /// `true` for a good document (exit code 0), `false` for problems or an unreadable file (exit code 2).
    pub ok: bool,
}

/// Reads `path` and checks it with [`qa_core::doc::parse`].
///
/// A good document gives `OK` and its hash. A bad one gives one `line N: ...` per problem.
/// A file that can't be read gives `ok: false` and a clear message.
#[must_use]
pub fn lint_doc(path: &Path) -> LintOutput {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return LintOutput {
                text: format!("Cannot read {}: {error}\n", path.display()),
                ok: false,
            };
        }
    };
    match qa_core::doc::parse(&bytes) {
        Ok(model) => LintOutput {
            text: format!("OK\nDocument hash: {}\n", model.hash),
            ok: true,
        },
        Err(error) => {
            let mut text = format!("{error}\n");
            let count = error.0.len();
            let _ = writeln!(
                text,
                "{count} problem{} in {}",
                if count == 1 { "" } else { "s" },
                path.display()
            );
            LintOutput { text, ok: false }
        }
    }
}
