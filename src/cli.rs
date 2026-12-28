use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(author, version, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Lists the blocks and categories of a BinaryCIF file, or one category's columns
    Inspect {
        /// Path to the BinaryCIF file (.bcif or .bcif.gz)
        input: String,
        /// Show this category's columns: type, missing values, and encoding
        #[arg(short, long)]
        category: Option<String>,
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Exports one category as CSV, TSV, JSON, or JSON Lines
    Get {
        /// Path to the BinaryCIF file (.bcif or .bcif.gz)
        input: String,
        /// Category to export, e.g. atom_site (the leading underscore is optional)
        category: String,
        /// Data block to read (default: the first block that has the category)
        #[arg(short, long)]
        block: Option<String>,
        /// Comma-separated columns to export (default: all)
        #[arg(short, long, value_delimiter = ',')]
        columns: Option<Vec<String>>,
        /// Output format. Missing values are empty in CSV/TSV and null in JSON.
        #[arg(short, long, value_enum, default_value_t = crate::commands::get::Format::Csv)]
        format: crate::commands::get::Format,
        /// Output file (default: standard output)
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Validates the structural integrity and encoding of a BinaryCIF file
    Validate {
        /// Path to the BinaryCIF file
        input: String,
    },
    /// Splits a BinaryCIF file into one file per data block
    Split {
        /// Path to the input BinaryCIF file
        input: String,
        /// Output directory for split files
        #[arg(short, long, default_value = ".")]
        output_dir: String,
    },
    /// Merges multiple BinaryCIF files into a single output
    Merge {
        /// Paths to the input BinaryCIF files
        inputs: Vec<String>,
        /// Path to the output BinaryCIF file
        #[arg(short, long)]
        output: String,
    },
    /// Converts BinaryCIF to text CIF, or text mmCIF to BinaryCIF
    Convert {
        /// Path to the input file: BinaryCIF (.bcif or .bcif.gz) for "cif", text mmCIF (.cif or .cif.gz) for "bcif"
        input: String,
        /// Path to the output file
        #[arg(short, long)]
        output: String,
        /// Output format: "cif" (text) or "bcif" (BinaryCIF)
        #[arg(short, long)]
        format: String,
    },
}
