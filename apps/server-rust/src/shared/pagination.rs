use std::collections::HashMap;

use serde::Serialize;
use utoipa::ToSchema;

use crate::shared::error::{AppError, AppResult};

pub const DEFAULT_PAGE: u64 = 1;
pub const DEFAULT_LIMIT: u64 = 20;
pub const MAX_LIMIT: u64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pagination {
    pub page: u64,
    pub limit: u64,
    pub offset: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaginationMeta {
    pub page: u64,
    pub limit: u64,
    pub total: u64,
    pub total_pages: u64,
    pub has_next_page: bool,
    pub has_previous_page: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedResponse<T> {
    pub data: Vec<T>,
    pub meta: PaginationMeta,
}

impl Pagination {
    pub fn from_query(query: &HashMap<String, String>) -> AppResult<Self> {
        let page = match query.get("page") {
            None => DEFAULT_PAGE,
            Some(raw) => parse_positive_int(raw, "page")?,
        };
        let limit = match query.get("limit") {
            None => DEFAULT_LIMIT,
            Some(raw) => {
                let parsed = parse_positive_int(raw, "limit")?;
                if parsed > MAX_LIMIT {
                    return Err(AppError::bad_request(format!(
                        "Parâmetro limit deve estar entre 1 e {MAX_LIMIT}"
                    )));
                }
                parsed
            }
        };

        let offset = (page - 1)
            .checked_mul(limit)
            .filter(|v| i64::try_from(*v).is_ok())
            .ok_or_else(|| AppError::bad_request("Deslocamento de paginação fora do limite"))?;

        Ok(Self {
            page,
            limit,
            offset,
        })
    }

    pub fn response<T>(&self, data: Vec<T>, total: u64) -> PaginatedResponse<T> {
        let total_pages = if total == 0 {
            0
        } else {
            total.div_ceil(self.limit)
        };
        PaginatedResponse {
            data,
            meta: PaginationMeta {
                page: self.page,
                limit: self.limit,
                total,
                total_pages,
                has_next_page: self.page < total_pages,
                has_previous_page: self.page > 1,
            },
        }
    }
}

fn parse_positive_int(raw: &str, name: &str) -> AppResult<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::bad_request(format!(
            "Parâmetro {name} deve ser um inteiro positivo"
        )));
    }
    let value: u64 = raw.parse().map_err(|_| {
        AppError::bad_request(format!("Parâmetro {name} fora do intervalo permitido"))
    })?;
    if value == 0 {
        return Err(AppError::bad_request(format!(
            "Parâmetro {name} deve ser maior que zero"
        )));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_bounds() {
        let empty = HashMap::new();
        let p = Pagination::from_query(&empty).expect("default pagination");
        assert_eq!(p.page, 1);
        assert_eq!(p.limit, 20);
        assert_eq!(p.offset, 0);

        let resp = p.response(vec![1, 2], 45);
        assert_eq!(resp.meta.total_pages, 3);
        assert!(resp.meta.has_next_page);
        assert!(!resp.meta.has_previous_page);

        let empty_resp = p.response(Vec::<i32>::new(), 0);
        assert_eq!(empty_resp.meta.total_pages, 0);
        assert!(!empty_resp.meta.has_next_page);
    }

    #[test]
    fn rejects_invalid_params() {
        for (key, val) in [
            ("page", "0"),
            ("page", "-1"),
            ("page", "1.5"),
            ("limit", "0"),
            ("limit", "101"),
            ("limit", "abc"),
        ] {
            let mut map = HashMap::new();
            map.insert(key.to_owned(), val.to_owned());
            assert!(Pagination::from_query(&map).is_err());
        }
    }
}
