// Load the CSV file for a country with its code from CLI input.
// Some results:
// FR -> 0.206 (file), 0.215 (online data)
// DE -> 0.1 (file), 0.104 (online data)
// IT -> 0.166 (file), 0.167 (online data)

// use polars::prelude::*;
//-> {to enable passing the data to a plot}
use plotlars::polars::prelude::*;

// see: https://docs.rs/plotlars/latest/plotlars/struct.TimeSeriesPlot.html
use plotlars::{Axis, Legend, Line, Plot, Rgb, Shape, Text, TimeSeriesPlot};
//  These imports were unresolved before backend was added to Cargo.toml, but used here.
//  plotlars::Plot
//  plotlars::TimeSeriesPlot

// for STL decomposition
// use scirs2_series::decomposition::stl::{stl_decomposition, STLOptions};
// -> seasonal decomposition
use scirs2_series::decomposition::{decompose_seasonal, DecompositionModel};

use scirs2_core::ndarray::Array1;

// for numeric output: SD
use std_dev::{standard_deviation, StandardDeviationOutput};

// For reading the country code from CLI input
use std::env;
use std::process;

use rs_analysis::{code_to_path, extract_data_from_file, fetch_google_trends};

// for user input while the program is running
use rs_analysis::user_input::query_user_wait;

pub struct Country {
    pub code: String,
}

impl Country {
    /// Reads the country code from CLI input. Defaults to "FR".
    /// Possible improvement: check that the length equals 2.
    pub fn new(mut args: std::env::Args) -> Result<Country, &'static str> {
        args.next();

        let query = args.next()
            .unwrap_or("FR".to_string());
        
        Ok(Country { code: query })
    }
}

fn main() -> PolarsResult<()> {
    // Read the CLI input.
    let country = Country::new(env::args()).unwrap_or_else(|err| {
        eprintln!("Problem parsing arguments: {}", err);
        process::exit(1);
    });
    
    // println!("Data from the file: {}", code_to_path(&country.code));
    
    // (data extraction from file)
    // let df_time_py = extract_data_from_file(&code_to_path(&country.code))?;
    // -> (data extraction from Google servers, error of connection to server is mapped to PolarsError)
    let df_time_py = fetch_google_trends(&country.code)
        .map_err(|e| PolarsError::ComputeError(e.to_string().into()))?;
    
        // Print the DataFrame to the screen
    println!("DataFrame for Python with dates:");
    println!("{:?}", df_time_py);
    // -> shape: (194, 2) , 2 columns "Time", "Python" of dtypes : date, i64
    plot_historical(&df_time_py).plot(); // Plot the data.
    
    // Cast the "Python" column from column of i64 to Array1 of f64
    let array_py = cast_py_double_array(&df_time_py)?;
    println!("Data as an array: {:?}", array_py); // Check the extracted data array

    // Compute mean && SD of the original data.
    let ref_array_as_slice = &array_py.as_slice();
    // borrowing is used here to ensure 'array_py' can be reused later. mean: 42.9

    let std_full = result_just_std(ref_array_as_slice)?;
    println!("SD: {}", std_full); // 22.4
    
    // Seasonal decomposition
    let result = decompose_seasonal(&array_py, 12, DecompositionModel::Additive)
        .expect("decomposition should succeed");

    let std_seasonal2 = result_just_std(&result.seasonal.as_slice())?;
    println!("SD of the seasonal part: {}", std_seasonal2); // 4.6
    
    println!("Ratio: {}", std_seasonal2 / std_full);
    // 0.206
    
    Ok(())
}

// Data extraction from files.

/*
/// Country code (DE, FR, IT) -> path to the file
/// Example: "FR" -> "../dat/FR_2010_2025.csv"
fn code_to_path(country_code: &str) -> String {
    format!("../dat/{}_2010_2025.csv", country_code)
}


/// Extracts historical data from a file.
/// DF with 2 columns: 'Time' (date), 'Python' (i64) , 1 row per month.
fn extract_data_from_file(file_path: &str) -> PolarsResult<DataFrame>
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
*/

// Plotting

/// Plot the data.
/// This minimal plot can be made "prettier" 
/// by adding ticks and vertical lines at September.
/// Input: DF with 2 columns
///     "Time" (independent)
///     "Python" (dependent)
/// Output: TimeSeriesPlot instance.
fn plot_historical(df_time_py: &DataFrame) -> TimeSeriesPlot {
    TimeSeriesPlot::builder()
        .data(&df_time_py)
        .x("Time")
        .y("Python")
        .build()
        // .plot()
}

// fns for Data analysis. The rest will join.

/// Cast the "Python" column from i64 to Array1 of f64
fn cast_py_double_array(df_time_py: &DataFrame) -> PolarsResult<Array1<f64>>
{
    // 1. Cast the "Python" column from i64 to f64
    let py_series = df_time_py
        .column("Python")?
        .cast(&DataType::Float64)?;

    // 2. Collect into a Vec<f64> (handling potential nulls if any exist)
    let py_vec: Vec<f64> = py_series
        .f64()?
        .into_no_null_iter()
        .collect();

    // 3. Convert to scirs2_core's Array1<f64>
    let array_py: Array1<f64> = Array1::from_vec(py_vec);
    
    Ok(array_py)
}

/// Input: data (&Option<&[f64]>).
///   The first reference is for explicitly borrowing data,
///   Option id for a noncontiguous Array upstream may lead to None ,
///   the 2nd reference is for passing the expected input type to the fn 
///   'standard_deviation' .
/// Output: Result<StandardDeviationOutput>
fn result_std(ref_opt_data: &Option<&[f64]>) -> PolarsResult<StandardDeviationOutput<f64>>
{
    let std_full = standard_deviation((*ref_opt_data)
        .expect("Expected contiguous data"));

    Ok(std_full)
}

/// Same input as 'result_std' (&Option<&[f64]>).
/// Output: standard_deviation (f64)
fn result_just_std(ref_opt_data: &Option<&[f64]>) -> PolarsResult<f64>
{
    let std_full = result_std(ref_opt_data)
        .expect("Expected a contiguous array"); // mean: 42.9

    Ok(std_full.standard_deviation)
}
