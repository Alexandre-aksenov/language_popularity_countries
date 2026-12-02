// Data extraction from files.

// use plotlars::polars::prelude::{col, CsvReadOptions, DataFrame, PolarsResult, StrptimeOptions};
// (this proposition by RR does not include the method CsvReadOptions.finish() )
// ->
use plotlars::polars::prelude::*;

/// Country code (DE, FR, IT) -> path to the file
/// Example: "FR" -> "../dat/FR_2010_2025.csv"
pub fn code_to_path(country_code: &str) -> String {
    format!("../dat/{}_2010_2025.csv", country_code)
}


/// Extracts historical data from a file.
/// DF with 2 columns: 'Time' (date), 'Python' (i64) , 1 row per month.
pub fn extract_data_from_file(file_path: &str) -> PolarsResult<DataFrame>
{
    // Read the CSV file into a Polars DataFrame
    let df = CsvReadOptions::default()
        .with_has_header(true) // CsvReadOptions
        .try_into_reader_with_file_path(Some(file_path.into()))? // CsvReader<File>
        .finish()?; // DataFrame

    // Extract the column with indices
    let df_time_py = df.select(["Time", "Python"])?;

    // Convert the type of column "Time" from "str" to Chrono.
    // Suggested by Gemini
    let df_time_py = df_time_py
        .lazy()
        .with_columns([
            col("Time")
                .str()
                .to_date(StrptimeOptions { // https://docs.rs/crate/polars-plan/0.55.2#method.to_date
                    format: Some("%Y-%m-%d".into()),
                    ..Default::default()
                })
        ])// LazyFrame
        .collect()?;

    Ok(df_time_py)
}