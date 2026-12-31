use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;
use soundbot_server::app::ApiDoc;
use utoipa::OpenApi as _;

fn collect_axum_routes_from_source(http_dir: &Path) -> BTreeSet<(String, String)> {
    let mut routes = BTreeSet::new();
    let entries = std::fs::read_dir(http_dir).expect("read interfaces/http");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read http module");
        let bytes = src.as_bytes();
        let mut cursor = 0;
        while let Some(pos) = src[cursor..].find(".route(") {
            let start = cursor + pos + ".route(".len();
            let mut depth = 1usize;
            let mut idx = start;
            let mut in_string = false;
            let mut escaped = false;
            while idx < bytes.len() && depth > 0 {
                let b = bytes[idx];
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        in_string = false;
                    }
                } else {
                    match b {
                        b'"' => in_string = true,
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                }
                idx += 1;
            }
            let call_body = &src[start..idx.saturating_sub(1)];
            cursor = idx;

            // Extract first quoted string as the route path
            let Some(q1) = call_body.find('"') else {
                continue;
            };
            let rest = &call_body[q1 + 1..];
            let Some(q2) = rest.find('"') else {
                continue;
            };
            let route_path = rest[..q2].trim().to_owned();
            if !route_path.starts_with("/api/") {
                continue;
            }
            let method_expr = &rest[q2 + 1..];
            for (needle, method) in [
                ("get(", "get"),
                ("post(", "post"),
                ("put(", "put"),
                ("patch(", "patch"),
                ("delete(", "delete"),
            ] {
                // Match standalone `get(`, `.get(`, `routing::get(`
                let mut search_from = 0;
                while let Some(mpos) = method_expr[search_from..].find(needle) {
                    let abs = search_from + mpos;
                    let prev_char = if abs == 0 {
                        None
                    } else {
                        method_expr[..abs].chars().next_back()
                    };
                    let is_boundary =
                        prev_char.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
                    if is_boundary {
                        routes.insert((method.to_owned(), route_path.clone()));
                    }
                    search_from = abs + needle.len();
                }
            }
        }
    }
    routes
}

fn collect_refs(value: &Value, refs: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(r)) = map.get("$ref") {
                refs.insert(r.clone());
            }
            for v in map.values() {
                collect_refs(v, refs);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_refs(item, refs);
            }
        }
        _ => {}
    }
}

#[test]
fn openapi_matches_every_axum_http_route_and_has_valid_refs() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let http_dir = manifest_dir.join("src/interfaces/http");
    let axum_routes = collect_axum_routes_from_source(&http_dir);
    assert!(
        axum_routes.len() >= 157,
        "expected at least 157 Axum HTTP operations, found {}",
        axum_routes.len()
    );

    let spec = serde_json::to_value(ApiDoc::openapi()).expect("serialize openapi");
    let paths_obj = spec["paths"].as_object().expect("openapi.paths object");

    let mut openapi_routes = BTreeSet::new();
    let mut missing_path_params = Vec::new();
    for (path_key, path_item) in paths_obj {
        let Some(methods) = path_item.as_object() else {
            continue;
        };
        // Collect `{param}` placeholders from path
        let mut expected_params = BTreeSet::new();
        let mut rest = path_key.as_str();
        while let Some(open) = rest.find('{') {
            if let Some(close) = rest[open + 1..].find('}') {
                expected_params.insert(rest[open + 1..open + 1 + close].to_owned());
                rest = &rest[open + 1 + close + 1..];
            } else {
                break;
            }
        }

        for method in ["get", "post", "put", "patch", "delete"] {
            if let Some(op) = methods.get(method) {
                openapi_routes.insert((method.to_owned(), path_key.clone()));

                let declared_path_params: BTreeSet<String> = op
                    .get("parameters")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|p| p.get("in").and_then(Value::as_str) == Some("path"))
                    .filter_map(|p| p.get("name").and_then(Value::as_str).map(ToOwned::to_owned))
                    .collect();

                for param in &expected_params {
                    if !declared_path_params.contains(param) {
                        missing_path_params.push(format!(
                            "{} {} missing path parameter `{}`",
                            method.to_uppercase(),
                            path_key,
                            param
                        ));
                    }
                }
            }
        }
    }

    let missing_in_openapi: Vec<_> = axum_routes.difference(&openapi_routes).collect();
    let extra_in_openapi: Vec<_> = openapi_routes.difference(&axum_routes).collect();

    assert!(
        missing_in_openapi.is_empty(),
        "Axum routes missing from OpenAPI ({}): {:#?}",
        missing_in_openapi.len(),
        missing_in_openapi
    );
    assert!(
        extra_in_openapi.is_empty(),
        "OpenAPI routes missing from Axum ({}): {:#?}",
        extra_in_openapi.len(),
        extra_in_openapi
    );
    assert!(
        missing_path_params.is_empty(),
        "OpenAPI operations missing path params ({}): {:#?}",
        missing_path_params.len(),
        missing_path_params
    );

    let schemas = spec["components"]["schemas"]
        .as_object()
        .expect("components.schemas");
    let mut refs = BTreeSet::new();
    collect_refs(&spec, &mut refs);
    let mut unresolved = BTreeMap::new();
    for r in refs {
        if let Some(name) = r.strip_prefix("#/components/schemas/")
            && !schemas.contains_key(name)
        {
            unresolved.insert(r, "missing schema");
        }
    }
    assert!(
        unresolved.is_empty(),
        "Unresolved OpenAPI $ref schemas ({}): {:#?}",
        unresolved.len(),
        unresolved
    );
}
