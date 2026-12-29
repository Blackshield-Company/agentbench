use crate::error::{BenchError, BenchResult};
use serde::Deserialize;
use std::collections::HashMap;

/// Load a dataset from HuggingFace Hub
pub async fn load_dataset(
    dataset_name: &str,
    split: &str,
    subset: Option<&str>,
    limit: Option<usize>,
) -> BenchResult<Vec<HashMap<String, serde_json::Value>>> {
    load_dataset_from(
        "https://datasets-server.huggingface.co/rows",
        dataset_name,
        split,
        subset,
        limit,
    )
    .await
}

async fn load_dataset_from(
    endpoint: &str,
    dataset_name: &str,
    split: &str,
    subset: Option<&str>,
    limit: Option<usize>,
) -> BenchResult<Vec<HashMap<String, serde_json::Value>>> {
    let requested = limit.unwrap_or(100);
    let client = reqwest::Client::new();
    let mut rows = Vec::with_capacity(requested.min(100));
    let mut offset = 0;

    while rows.len() < requested {
        let length = (requested - rows.len()).min(100);
        let offset_value = offset.to_string();
        let length_value = length.to_string();
        let response = client
            .get(endpoint)
            .query(&[
                ("dataset", dataset_name),
                ("config", subset.unwrap_or("default")),
                ("split", split),
                ("offset", offset_value.as_str()),
                ("length", length_value.as_str()),
            ])
            .send()
            .await
            .map_err(BenchError::Http)?;

        if !response.status().is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(BenchError::Benchmark(format!(
                "HuggingFace API error: {}",
                text
            )));
        }

        let data: HuggingFaceResponse = response.json().await?;
        let received = data.rows.len();
        rows.extend(data.rows.into_iter().map(|row| row.row));
        if received < length {
            break;
        }
        offset += received;
    }

    rows.truncate(requested);
    Ok(rows)
}

#[derive(Debug, Deserialize)]
struct HuggingFaceResponse {
    rows: Vec<HuggingFaceRow>,
}

#[derive(Debug, Deserialize)]
struct HuggingFaceRow {
    row: HashMap<String, serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::load_dataset_from;
    use axum::extract::{Query, State};
    use axum::response::Json;
    use axum::routing::get;
    use axum::Router;
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Requests = Arc<Mutex<Vec<(usize, usize)>>>;

    async fn rows(
        Query(params): Query<HashMap<String, String>>,
        State(requests): State<Requests>,
    ) -> Json<Value> {
        assert!(!params.contains_key("limit"));
        assert_eq!(params.get("dataset").map(String::as_str), Some("org/data"));
        assert_eq!(params.get("config").map(String::as_str), Some("default"));
        assert_eq!(params.get("split").map(String::as_str), Some("test"));
        let offset = params.get("offset").unwrap().parse::<usize>().unwrap();
        let length = params.get("length").unwrap().parse::<usize>().unwrap();
        requests.lock().unwrap().push((offset, length));
        let rows: Vec<_> = (offset..(offset + length).min(250))
            .map(|index| json!({"row": {"id": index}}))
            .collect();
        Json(json!({"rows": rows}))
    }

    #[tokio::test]
    async fn honors_row_limits_and_paginates_large_requests() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/rows", get(rows))
            .with_state(requests.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let endpoint = format!("http://{}/rows", address);

        let one = load_dataset_from(&endpoint, "org/data", "test", None, Some(1))
            .await
            .unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].get("id").and_then(Value::as_u64), Some(0));
        assert_eq!(requests.lock().unwrap().as_slice(), &[(0, 1)]);

        requests.lock().unwrap().clear();
        let all = load_dataset_from(&endpoint, "org/data", "test", None, Some(250))
            .await
            .unwrap();
        assert_eq!(all.len(), 250);
        assert_eq!(all[249].get("id").and_then(Value::as_u64), Some(249));
        assert_eq!(
            requests.lock().unwrap().as_slice(),
            &[(0, 100), (100, 100), (200, 50)]
        );

        server.abort();
    }
}
