use clap::Parser;
use open_bcif::cli::{Cli, Commands};
use open_bcif::commands;
use std::fs::File;
use std::io::{self, BufWriter, Write};

fn main() -> anyhow::Result<()> {
    env_logger::init();
    let cli = Cli::parse();

    let result = match cli.command {
        Commands::Inspect {
            input,
            category,
            json,
        } => {
            let mut out = BufWriter::new(io::stdout().lock());
            commands::inspect::inspect(&input, category.as_deref(), json, &mut out)
                .and_then(|()| Ok(out.flush()?))
        }
        Commands::Get {
            input,
            category,
            block,
            columns,
            format,
            output,
        } => {
            let out: Box<dyn Write> = match &output {
                Some(path) => Box::new(BufWriter::new(File::create(path)?)),
                None => Box::new(BufWriter::new(io::stdout().lock())),
            };
            commands::get::get(
                &input,
                &category,
                block.as_deref(),
                columns.as_deref(),
                format,
                out,
            )
        }
        Commands::Validate { input } => commands::validate::validate(&input),
        Commands::Split { input, output_dir } => commands::split::split(&input, &output_dir),
        Commands::Merge { inputs, output } => commands::merge::merge(&inputs, &output),
        Commands::Convert {
            input,
            output,
            format,
        } => commands::convert::convert(&input, &output, &format),
    };

    // A closed pipe (e.g. `open-bcif get ... | head`) is not an error.
    if result.as_ref().err().is_some_and(is_broken_pipe) {
        return Ok(());
    }
    result
}

/// True if writing failed because the reader of our output went away. The I/O error
/// can arrive bare or wrapped by the CSV or JSON writer.
fn is_broken_pipe(error: &anyhow::Error) -> bool {
    let kind = if let Some(e) = error.downcast_ref::<io::Error>() {
        Some(e.kind())
    } else if let Some(e) = error.downcast_ref::<csv::Error>() {
        match e.kind() {
            csv::ErrorKind::Io(e) => Some(e.kind()),
            _ => None,
        }
    } else {
        error
            .downcast_ref::<serde_json::Error>()
            .and_then(serde_json::Error::io_error_kind)
    };
    kind == Some(io::ErrorKind::BrokenPipe)
}
