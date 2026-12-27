// Data extraction from files.

// use plotlars::polars::prelude::{col, CsvReadOptions, DataFrame, PolarsResult, StrptimeOptions};
// (this proposition by RR does not include the method CsvReadOptions.finish() )
// ->
pub mod fetch_data {
    use plotlars::polars::prelude::*;

    // For scraping from Google Trends:
    use reqwest::blocking::{Client, Response};
    use reqwest::StatusCode;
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

    /// Fetches monthly Python popularity for a country as a Polars DataFrame.
    /// Google Trends uses an unofficial API which may change or rate-limit requests.
    pub fn fetch_google_trends(geo: &str) -> Result<DataFrame, Box<dyn Error>> {
        let client = Client::builder()
            .cookie_store(true)
            .timeout(Duration::from_secs(30))
            .user_agent("Mozilla/5.0")
            .build()?;

        let mut requests = RequestPolicy::new(std::thread::sleep);
        let (widget_request, token) = fetch_timeseries_widget(&client, geo, &mut requests)?;
        let csv_text = fetch_timeseries_csv(&client, &widget_request, &token, &mut requests)?;
        trends_csv_to_dataframe(&csv_text)
    }

    const HL: &str = "en-US";
    const TZ: &str = "-60";

    /// Retry a 429 once, and pace later requests after a successful retry.
    /// Counts include every request attempt and every one-second wait.
    struct RequestPolicy<S> {
        paced: bool,
        sleep: S,
        request_count: usize,
        wait_count: usize,
    }

    impl<S: FnMut(Duration)> RequestPolicy<S> {
        fn new(sleep: S) -> Self {
            Self { paced: false, sleep, request_count: 0, wait_count: 0 }
        }

        fn wait(&mut self) {
            self.wait_count += 1;
            (self.sleep)(Duration::from_secs(1));
        }

        /// Attempt a request. 
        /// In case of the error 429: 
        ///    wait for 1 second,
        ///    retry,
        ///    update the parameters (fields of the instance) for future requests using this policy.
        /// Input:
        ///    make_request ( impl FnMut() -> reqwest::Result<Response> ) :
        ///        function object consisting of making the "request"
        ///        (request to Google Trends in real application, to a local server in the tests).
        /// Returns:
        ///    response of the last request ( reqwest::Result<Response> ).
        fn send(&mut self, mut make_request: impl FnMut() -> reqwest::Result<Response>) -> reqwest::Result<Response> {
            if self.paced {
                self.wait();
            }
            self.request_count += 1;
            let response = make_request()?;
            match response.status() {
                StatusCode::TOO_MANY_REQUESTS => { // status 429
                    self.wait();
                    self.request_count += 1;
                    let response = make_request()?.error_for_status()?;
                    self.paced = true;
                    Ok(response)
                }
                _ => response.error_for_status(),
            }
        }
    }

    
    /// Warm up the cookie session, then obtain the TIMESERIES request and token.
    fn fetch_timeseries_widget(client: &Client, geo: &str, requests: &mut RequestPolicy<impl FnMut(Duration)>) -> Result<(String, String), Box<dyn Error>> {
        let request = json!({
            "comparisonItem": [{
                "keyword": "/m/05z1_",
                "geo": geo,
                "time": "2010-01-01 2025-12-31"
            }],
            "category": 0,
            "property": ""
        }).to_string();

        requests.send(|| client.get("https://trends.google.com/")
            .query(&[("geo", geo)])// incompatible with reqwest=0.13.5
            .send())?;

        let response = requests.send(|| client.get("https://trends.google.com/trends/api/explore")
            .query(&[("hl", HL), ("tz", TZ), ("req", request.as_str())])
            .send())?
            .text()?;

        extract_timeseries_widget(&response)
    }

    /// Extract the TIMESERIES request and token from an explore response.
    /// Specific to the format of Google Trends responses of autumn 2026.
    /// See the test functions:
    ///    extracts_timeseries_widget_with_or_without_xssi_guard,
    ///    rejects_invalid_explore_responses.
    fn extract_timeseries_widget(response: &str) -> Result<(String, String), Box<dyn Error>> {
        // Google may prefix its JSON response with an XSSI guard.
        // This instruction decomposes checks whether the response  starts with ")]}".
        // In this case, `json_text` is everything after ")]}(.)*\n"
        // If not, `json_text` is the response itself.
        let json_text = if response.starts_with(")]}") {
            response.split_once('\n')
                .ok_or_else(|| io::Error::other("Invalid Google Trends JSON prefix"))?.1
                // .1 : select the suffix AFTER the first '\n' .
        } else {
            response
        };
        // end of possible subfn

        // Processing `json_text` as JSON data.
        let data: Value = serde_json::from_str(json_text)?;

        // widget (&Value) : pointer to the item labelled "TIMESERIES"
        let widget = data["widgets"].as_array() // Option<&Vec<...>>
            .and_then(|widgets| widgets.iter().find(|w| w["id"] == "TIMESERIES"))// Option<&Value>
            .ok_or_else(|| io::Error::other("TIMESERIES widget not found"))?;

        // Extracting the fields "token" and "request" from the `widget`.
        let token = widget["token"].as_str()
            .ok_or_else(|| io::Error::other("Widget token missing"))?;

        let widget_request = widget.get("request")
            .filter(|value| !value.is_null())
            .ok_or_else(|| io::Error::other("Widget request missing"))?
            .to_string();

        Ok((widget_request, token.to_string()))
    }

    /// Download the CSV using the widget credentials and the same cookie session.
    fn fetch_timeseries_csv(client: &Client, widget_request: &str, token: &str, requests: &mut RequestPolicy<impl FnMut(Duration)>) -> Result<String, Box<dyn Error>> {
        Ok(requests.send(|| client
            .get("https://trends.google.com/trends/api/widgetdata/multiline/csv")
            .query(&[
                ("hl", HL), ("tz", TZ), ("req", widget_request),
                ("token", token),
            ])
            .send())?
            .text()?)
    }

    /// Convert monthly CSV rows to Time (Date) and Python (i64) columns.
    fn trends_csv_to_dataframe(csv_text: &str) -> Result<DataFrame, Box<dyn Error>> {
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

    #[cfg(test)]
    mod tests {
        use super::{extract_timeseries_widget, trends_csv_to_dataframe, RequestPolicy};
        use plotlars::polars::prelude::*;
        use reqwest::{blocking::Client, StatusCode};
        use std::{cell::RefCell, io::{Read, Write}, net::TcpListener, rc::Rc, thread, time::Duration};

        #[test]
        fn extracts_timeseries_widget_with_or_without_xssi_guard() {
            let json = r#"{"widgets":[{"id":"OTHER"},{"id":"TIMESERIES","token":"abc","request":{"time":"2010"}}]}"#;
            let guarded_response = format!(")]}}'\n{json}"); // JSON with ANSSI guard, which is added by Google Trends.
            assert_eq!(guarded_response, concat!(")]}'\n", r#"{"widgets":[{"id":"OTHER"},{"id":"TIMESERIES","token":"abc","request":{"time":"2010"}}]}"#));

            // Run `extract_timeseries_widget` twice and check the answers.
            for response in [json.to_string(), guarded_response] {
                let (request, token) = extract_timeseries_widget(&response).unwrap();
                assert_eq!(request, r#"{"time":"2010"}"#);
                assert_eq!(token, "abc");
            }
        }

        #[test]
        fn rejects_invalid_explore_responses() {
            for response in [
                ")]}'",
                "not json",
                r#"{"widgets":[]}"#,
                r#"{"widgets":[{"id":"TIMESERIES","request":{}}]}"#,
                r#"{"widgets":[{"id":"TIMESERIES","token":"abc","request":null}]}"#,
            ] {
                assert!(extract_timeseries_widget(response).is_err());
            }
        }

        /// The local server for testing.
        fn server(statuses: &'static [u16]) -> (String, thread::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let handle = thread::spawn(move || {
                for status in statuses {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = [0; 4096];
                    stream.read(&mut request).unwrap();
                    write!(stream, "HTTP/1.1 {status} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                }
            });
            (url, handle)
        }

        #[test]
        fn successful_requests_are_not_delayed() {
            let (url, server) = server(&[200, 200, 200]);
            let mut waits = Vec::new();
            let mut policy = RequestPolicy::new(|duration| waits.push(duration));
            let client = Client::new();
            for expected_requests in 1..=3 {
                policy.send(|| client.get(&url).send()).unwrap();
                assert_eq!(policy.request_count, expected_requests);
                assert_eq!(policy.wait_count, 0);
                assert!(!policy.paced);
            }
            assert!(waits.is_empty());
            server.join().unwrap();
        }

        #[test]
        fn retry_then_pace_following_requests() {
            let (url, server) = server(&[200, 429, 200, 200, 429, 200]);
            let waits = Rc::new(RefCell::new(Vec::new()));
            let recorded = waits.clone();
            let mut policy = RequestPolicy::new(move |duration| recorded.borrow_mut().push(duration));
            let client = Client::new();
            for (expected_requests, expected_waits) in [(1, 0), (3, 1), (4, 2), (6, 4)] {
                policy.send(|| client.get(&url).send()).unwrap();
                assert_eq!(policy.request_count, expected_requests);
                assert_eq!(policy.wait_count, expected_waits);
                assert_eq!(waits.borrow().len(), expected_waits);
            }
            assert!(waits.borrow().iter().all(|wait| *wait == Duration::from_secs(1)));
            server.join().unwrap();
        }

        #[test]
        fn retry_is_bounded_and_other_errors_are_not_retried() {
            for (statuses, expected, waits_expected) in [
                (&[429, 429][..], StatusCode::TOO_MANY_REQUESTS, 1),
                (&[429, 500][..], StatusCode::INTERNAL_SERVER_ERROR, 1),
                (&[500][..], StatusCode::INTERNAL_SERVER_ERROR, 0),
            ] {
                let (url, server) = server(statuses);
                let mut waits = Vec::new();
                let mut policy = RequestPolicy::new(|duration| waits.push(duration));
                let error = policy.send(|| Client::new().get(&url).send()).unwrap_err();
                assert_eq!(error.status(), Some(expected));
                assert_eq!(policy.request_count, statuses.len());
                assert_eq!(policy.wait_count, waits_expected);
                assert_eq!(waits, vec![Duration::from_secs(1); waits_expected]);
                server.join().unwrap();
            }
        }

        #[test]
        fn converts_monthly_csv_to_dataframe() {
            let csv = "Category: All categories\n\nMonth,Python\n2010-01,42\n2010-02,<1\n";
            let df = trends_csv_to_dataframe(csv).unwrap();
            assert_eq!(df.shape(), (2, 2));
            let dates = df.column("Time").unwrap();
            assert_eq!(dates.dtype(), &DataType::Date);
            let dates = dates.cast(&DataType::String).unwrap();
            assert_eq!(dates.str().unwrap().get(0), Some("2010-01-01"));
            assert_eq!(dates.str().unwrap().get(1), Some("2010-02-01"));
            let scores = df.column("Python").unwrap().i64().unwrap();
            assert_eq!(scores.get(0), Some(42));
            assert_eq!(scores.get(1), Some(0));
        }

        #[test]
        fn rejects_invalid_or_empty_csv() {
            assert!(trends_csv_to_dataframe("metadata only").is_err());
            assert!(trends_csv_to_dataframe("metadata\n\nMonth,Python\n").is_err());
            assert!(trends_csv_to_dataframe("metadata\n\nMonth,Python\n2010-01,invalid\n").is_err());
        }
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


pub mod plot {
    use plotlars::polars::prelude::*;
    use plotlars::{Axis, TimeSeriesPlot};
    // full list from the example:
    // use plotlars::{Axis, Legend, Line, Plot, Rgb, Shape, Text, TimeSeriesPlot};

    /// Plot the data.
    /// Marks September and the first and last observations on the x-axis.
    /// The last tick is unlabeled to avoid overlapping the preceding label.
    /// Input: DF with 2 columns
    ///     "Time" (independent)
    ///     "Python" (dependent)
    /// Output: TimeSeriesPlot instance.
    /// see: https://docs.rs/plotlars/latest/plotlars/struct.TimeSeriesPlot.html
    pub fn plot_historical(df_time_py: &DataFrame) -> PolarsResult<TimeSeriesPlot> {
        let time = df_time_py.column("Time")?;
        
        // can be converted to a fn time: &Column -> (values: Vec<f64>, labels: Vec<String>)
        time.date()?;
        let dates = time.cast(&DataType::String)?; // Column
        let dates = dates.str()?; // &StringChunked: https://docs.pola.rs/api/rust/dev/polars/datatypes/type.StringChunked.html
        let (values, labels) = date_ticks((0..dates.len()).map(|index| dates.get(index)))?;
        // end of possible subfn
        
        let axis = Axis::new().tick_values(values).tick_labels(labels);

        Ok(TimeSeriesPlot::builder()
            .data(&df_time_py)
            .x("Time")
            .y("Python")
            .x_axis(&axis)
            .build())
        // .plot()
    }

    /// Builds ticks from nullable date strings.
    /// Input. dates: ExactSizeIterator of Option<&str>
    ///     (see: https://doc.rust-lang.org/beta/core/iter/trait.ExactSizeIterator.html ) .
    ///     Iterator makes this fn more general, allows testing without building a Polars column.
    ///     Option allows accepting possible missing values in the Column in input of 'plot_historical'
    ///     
    /// Result if ok:
    ///    indices of ticks to be shown (Vec<f64>),
    ///    labels (Vec<String>).
    /// 
    /// Error if: 
    ///    None is present in input,
    ///    one of strings is shorter than 7 characters.
    fn date_ticks<'a>(dates: impl ExactSizeIterator<Item = Option<&'a str>>) -> PolarsResult<(Vec<f64>, Vec<String>)> {
        let len = dates.len(); // requires the trait 'ExactSizeIterator'
        if len < 2 {
            return Err(PolarsError::ComputeError("At least two dates are required for the plot".into()));
        }
        let mut values = Vec::new();
        let mut labels = Vec::new();
        for (index, date) in dates.enumerate() {
            let date = date.ok_or_else(|| PolarsError::ComputeError("Time contains a null date".into()))?;
            let month = date.get(5..7).ok_or_else(|| PolarsError::ComputeError("Invalid date".into()))?;
            let year = date.get(2..4).ok_or_else(|| PolarsError::ComputeError("Invalid date".into()))?;
            if index == 0 || index == len - 1 || month == "09" {
                values.push(index as f64);
                labels.push(if index == len - 1 { String::new() } else { format!("{month}/{year}") });
            }
        }
        Ok((values, labels))
    }

    #[cfg(test)]
    mod tests {
        use super::{date_ticks, plot_historical};
        use plotlars::polars::prelude::*;


        #[test]
        fn builds_plot_from_polars_dates() {
            let dates = Column::new("Time".into(), &["2010-01-01", "2010-09-01", "2025-12-01"]);
            let scores = Column::new("Python".into(), &[10_i64, 20, 30]);
            let df = DataFrame::new_infer_height(vec![dates, scores]).unwrap()
                .lazy()
                .with_columns([col("Time").str().to_date(StrptimeOptions {
                    format: Some("%Y-%m-%d".into()),
                    ..Default::default()
                })])
                .collect().unwrap();
            assert!(plot_historical(&df).is_ok());
        }

        #[test]
        fn ticks_include_endpoints_and_septembers_without_duplicates() {
            let dates = ["2010-01-01", "2010-09-01", "2011-09-01", "2011-12-01"];
            let (values, labels) = date_ticks(dates.into_iter().map(Some)).unwrap();
            assert_eq!(values, [0.0, 1.0, 2.0, 3.0]);
            assert_eq!(labels, ["01/10", "09/10", "09/11", ""]);

            let dates = ["2010-09-01", "2011-09-01"];
            let (values, labels) = date_ticks(dates.into_iter().map(Some)).unwrap();
            assert_eq!(values, [0.0, 1.0]);
            assert_eq!(labels, ["09/10", ""]);
        }

        #[test]
        fn rejects_missing_or_insufficient_dates() {
            assert!(date_ticks([Some("2010-01-01"), None].into_iter()).is_err());
            assert!(date_ticks([Some("2010-01-01")].into_iter()).is_err());
            assert!(date_ticks([Some("bad"), Some("2010-09-01")].into_iter()).is_err());
        }
    }
}

pub mod data_analysis {
    use plotlars::polars::prelude::{DataFrame, DataType, PolarsResult};
    
    // seasonal decomposition
    // use scirs2_series::decomposition::{decompose_seasonal, DecompositionModel};

    use scirs2_core::ndarray::Array1;

    // for numeric output: SD
    use std_dev::{standard_deviation, StandardDeviationOutput};

    
    /// Cast the "Python" column from i64 to Array1 of f64
    pub fn cast_py_double_array(df_time_py: &DataFrame) -> PolarsResult<Array1<f64>>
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
    pub fn result_just_std(ref_opt_data: &Option<&[f64]>) -> PolarsResult<f64>
    {
        let std_full = result_std(ref_opt_data)
            .expect("Expected a contiguous array"); // mean: 42.9

        Ok(std_full.standard_deviation)
    }
}
