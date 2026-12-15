use crate::span::{SourceMap, Span};

/// Whether to continue compilation or not.
pub enum CompilationStatus {
    /// Compilation should continue.
    Continue,
    /// Compilation should be aborted.
    Abort,
}

/// Diagnostic Context, stores the diagnostics collected throughout the compilation pipeline.
pub struct DiagCtxt {
    /// The vector of diagnostics.
    diags: Vec<Diag>,
}

impl DiagCtxt {
    pub const fn new() -> Self {
        Self { diags: Vec::new() }
    }

    /// Emits a diagnostic into the Diagnostic Context.
    pub fn emit(&mut self, diag: Diag) {
        self.diags.push(diag);
    }

    /// Gets the current compilation status.
    /// Currently, decides solely on whether there are errors or not.
    pub fn status(&self) -> CompilationStatus {
        if self.has_errors() {
            CompilationStatus::Abort
        } else {
            CompilationStatus::Continue
        }
    }

    pub fn has_errors(&self) -> bool {
        self.diags
            .iter()
            .any(|diag| matches!(diag.level, DiagLevel::Error))
    }

    pub fn diagnostics(&self) -> &[Diag] {
        &self.diags
    }
}

/// A diagnostic represents a singular issue that was found in the compilation pipeline.
pub struct Diag {
    /// The level of the diagnostic (kind of diagnostic).
    pub level: DiagLevel,
    /// The main message of the diagnostic.
    pub message: String,
    /// Main source code location for the diagnostic.
    pub primary_span: Option<Span>,
    /// Possible span and message pairs.
    pub labels: Vec<DiagLabel>,
    /// Additional notes.
    pub notes: Vec<String>,
}

impl Diag {
    /// Constructs an empty Diag.
    pub fn new(level: DiagLevel, message: impl Into<String>) -> Self {
        Self {
            level,
            message: message.into(),
            primary_span: None,
            labels: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Constructs an error diagnostic.
    pub fn error(message: impl Into<String>) -> Self {
        Self::new(DiagLevel::Error, message)
    }

    /// Constructs a warning diagnostic.
    pub fn warning(message: impl Into<String>) -> Self {
        Self::new(DiagLevel::Warning, message)
    }

    /// Populate the diagnostic with primary span information.
    pub fn with_span(mut self, span: Span) -> Self {
        self.primary_span = Some(span);
        self
    }

    /// Populate the diagnostic with a diagnostic label information.
    pub fn with_label(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(DiagLabel {
            span,
            message: message.into(),
        });
        self
    }

    /// Populate the diagnostic with a note.
    pub fn with_note(mut self, message: impl Into<String>) -> Self {
        self.notes.push(message.into());
        self
    }
}

pub struct DiagLabel {
    pub span: Span,
    pub message: String,
}

/// Level of the diagnostic.
pub enum DiagLevel {
    /// A warning does not neccessarily halt compilation.
    Warning,
    /// An error halts compilation.
    Error,
}

/// The struct used to render the diagnostics.
/// A diagnostic itself does not care how it is formatted.
/// Nor does it know which file the error orignates in, as that is encoded in Span instead.
pub struct Renderer<'a> {
    /// SourceMap is used to map Span -> FileId.
    source_map: &'a SourceMap,
}

impl<'a> Renderer<'a> {
    /// Construct a new Renderer.
    pub fn new(source_map: &'a SourceMap) -> Self {
        Self { source_map }
    }

    /// TODO LLM WARNING: This function was done completley by ChatGPT, it needs to be revised.
    /// I did not write this function myself.
    pub fn render(&self, diagnostic: &Diag, output: &mut impl std::fmt::Write) -> std::fmt::Result {
        let level = match diagnostic.level {
            DiagLevel::Error => "error",
            DiagLevel::Warning => "warning",
        };

        writeln!(output, "{level}: {}", diagnostic.message)?;

        if let Some(span) = &diagnostic.primary_span {
            self.render_span(span, true, None, output)?;
        }

        for label in &diagnostic.labels {
            self.render_span(&label.span, false, Some(&label.message), output)?;
        }

        for note in &diagnostic.notes {
            writeln!(output, "  = note: {note}")?;
        }

        writeln!(output)
    }

    /// TODO LLM WARNING: This function was done completley by ChatGPT, it needs to be revised.
    /// I did not write this function myself.
    fn render_span(
        &self,
        span: &Span,
        primary: bool,
        message: Option<&str>,
        output: &mut impl std::fmt::Write,
    ) -> std::fmt::Result {
        let idx = self.source_map.span_to_file(span);
        let file = self.source_map.get(idx);

        // Convert global offsets to file-local byte offsets.
        let start = (span.start() - file.offset) as usize;
        let end = match span.end().checked_sub(file.offset) {
            Some(end) => end as usize,
            None => return writeln!(output, "  = invalid span"),
        };

        if start > end
            || end > file.source.len()
            || !file.source.is_char_boundary(start)
            || !file.source.is_char_boundary(end)
        {
            return writeln!(output, "  = invalid span");
        }

        // Find the first and last lines covered by the span.
        let first_line = file
            .line_starts
            .partition_point(|&offset| offset as usize <= start)
            - 1;

        let last_line = if start == end {
            first_line
        } else {
            file.line_starts
                .partition_point(|&offset| (offset as usize) < end)
                - 1
        };

        let column = file.source[file.line_starts[first_line] as usize..start]
            .chars()
            .count()
            + 1;

        let width = (last_line + 1).to_string().len();

        let arrow = if primary { "-->" } else { ":::" };
        let marker = if primary { "^" } else { "-" };

        writeln!(
            output,
            " {:>width$} {}:{}:{}",
            arrow,
            file.path.display(),
            first_line + 1,
            column,
            width = width + 2,
        )?;

        writeln!(output, "{:>width$} |", "")?;

        for line in first_line..=last_line {
            let line_start = file.line_starts[line] as usize;

            let line_end = file
                .line_starts
                .get(line + 1)
                .map_or(file.source.len(), |&offset| offset as usize);

            let source = file.source[line_start..line_end].trim_end_matches(['\r', '\n']);

            let text_end = line_start + source.len();

            // Restrict the highlighted region to this line.
            let highlight_start = start.clamp(line_start, text_end);
            let highlight_end = end.clamp(line_start, text_end);

            let padding = file.source[line_start..highlight_start]
                .replace('\t', "    ")
                .chars()
                .count();

            let length = file.source[highlight_start..highlight_end]
                .replace('\t', "    ")
                .chars()
                .count()
                .max(1);

            writeln!(
                output,
                "{:>width$} | {}",
                line + 1,
                source.replace('\t', "    "),
            )?;

            write!(
                output,
                "{:>width$} | {}{}",
                "",
                " ".repeat(padding),
                marker.repeat(length),
            )?;

            if line == last_line {
                if let Some(message) = message {
                    write!(output, " {message}")?;
                }
            }

            writeln!(output)?;
        }

        writeln!(output, "{:>width$} |", "")
    }
}
