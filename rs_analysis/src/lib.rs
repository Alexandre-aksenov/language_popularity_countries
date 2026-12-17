// Data extraction from files.

// use plotlars::polars::prelude::{col, CsvReadOptions, DataFrame, PolarsResult, StrptimeOptions};
// (this proposition by RR does not include the method CsvReadOptions.finish() )
// ->
pub mod fetch_data {
    use plotlars::polars::prelude::*;

    // For scraping from Google Trends:
    use reqwest::blocking::Client;
    use serde_json::{json, Value};
    use std::{error::Error, io, time::Duration};


/// Country code (DE, FR, IT) -> path to the file
/// Example: "FR" -> "../dat/FR_2010_2025.csv"
/*
pub fn code_to_path(country_code: &str) -> String {
    format!("../dat/{}_2010_2025.csv", country_code)
}
*/

/// Extracts historical data from a file.
/// DF with 2 columns: 'Time' (date), 'Python' (i64) , 1 row per month.
/*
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
*/

/// Scrapes data about Python popularity from Google Trends
    pub fn fetch_google_trends(geo: &str) -> Result<DataFrame, Box<dyn Error>> {
        let client = Client::builder()
            .cookie_store(true)
            .timeout(Duration::from_secs(30))
            .user_agent("Mozilla/5.0")
            .build()?;

        let hl = "en-US";
        let tz = "-60";
        let request = json!({
            "comparisonItem": [{
                "keyword": "/m/05z1_",
                "geo": geo,
                "time": "2010-01-01 2025-12-31"
            }],
            "category": 0,
            "property": ""
        }).to_string();

        client.get("https://trends.google.com/")
            .query(&[("geo", geo)])// incompatible with reqwest=0.13.5
            .send()?
            .error_for_status()?;

        let response = client.get("https://trends.google.com/trends/api/explore")
            .query(&[("hl", hl), ("tz", tz), ("req", request.as_str())])
            .send()?
            .error_for_status()?
            .text()?;

        let json_text = if response.starts_with(")]}") {
            response.split_once('\n')
                .ok_or_else(|| io::Error::other("Invalid Google Trends JSON prefix"))?.1
        } else {
            &response
        };
        let data: Value = serde_json::from_str(json_text)?;
        let widget = data["widgets"].as_array()
            .and_then(|widgets| widgets.iter().find(|w| w["id"] == "TIMESERIES"))
            .ok_or_else(|| io::Error::other("TIMESERIES widget not found"))?;
        let token = widget["token"].as_str()
            .ok_or_else(|| io::Error::other("Widget token missing"))?;
        let widget_request = widget.get("request")
            .filter(|value| !value.is_null())
            .ok_or_else(|| io::Error::other("Widget request missing"))?
            .to_string();

        let csv_text = client
            .get("https://trends.google.com/trends/api/widgetdata/multiline/csv")
            .query(&[
                ("hl", hl), ("tz", tz), ("req", widget_request.as_str()),
                ("token", token),
            ])
            .send()?
            .error_for_status()?
            .text()?;

        // Match the Python function's two metadata lines before the header.
        let csv_body = csv_text.splitn(3, '\n').nth(2)
            .ok_or_else(|| io::Error::other("Missing CSV header"))?;
        let mut reader = csv::Reader::from_reader(csv_body.as_bytes());
        let mut dates = Vec::new();
        let mut scores = Vec::new();
        for row in reader.records() {
            let row = row?;
            let month = row.get(0).ok_or_else(|| io::Error::other("Missing month"))?;
            let score = row.get(1).ok_or_else(|| io::Error::other("Missing score"))?;
            dates.push(format!("{month}-01"));
            scores.push(if score.trim() == "<1" { 0_i64 } else { score.trim().parse()? });
        }
        if dates.is_empty() {
            return Err(io::Error::other("No Trends data returned").into());
        }

        let df = df!("Time" => dates, "Python" => scores)?;
        Ok(df.lazy().with_columns([
            col("Time").str().to_date(StrptimeOptions {
                format: Some("%Y-%m-%d".into()),
                ..Default::default()
            })
        ]).collect()?)
    }
}

// Query user's input until a country is received
pub mod user_input {
    use std::io;

    use rust_iso3166;

    pub fn query_user_wait() -> rust_iso3166::CountryCode
    {
        let mut candidate_move = None;

        while candidate_move.is_none() {
            println!("Please enter country code:");
            let mut input = String::new();
            io::stdin().read_line(&mut input).expect("Failed to read line");

            candidate_move = match input.trim().len() == 2 {
                true => {
                    input = input.trim().to_string().to_uppercase();
                    // Some(Country::new_from_code(input.trim()).unwrap())
                    match rust_iso3166::from_alpha2(&input) {
                        Some(c_code) => Some(c_code),
                        None => {println!("Country cannot be found"); None},
                    }
                },
                false => {println!("The code should be of length 2"); None},
            }
        }

        candidate_move.expect("The loop ended in an unexpected state.")
    }
}
