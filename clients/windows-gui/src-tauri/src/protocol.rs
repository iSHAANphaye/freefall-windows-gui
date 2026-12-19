//! Custom `freefall-img://` URI protocol serving locally cropped target
//! screenshots directly from memory so WebView2 decodes bytes off the JS main thread.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tauri::http::{Request, Response, StatusCode};

const MAX_CROPS: usize = 16;

#[derive(Default)]
struct Inner {
    order: VecDeque<String>,
    items: HashMap<String, Vec<u8>>,
}

#[derive(Clone, Default)]
pub struct CropStore {
    inner: Arc<Mutex<Inner>>,
}

impl CropStore {
    pub fn insert(&self, key: String, jpeg: Vec<u8>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.items.contains_key(&key) {
            guard.order.push_back(key.clone());
        }
        guard.items.insert(key, jpeg);
        while guard.order.len() > MAX_CROPS {
            if let Some(old) = guard.order.pop_front() {
                guard.items.remove(&old);
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.items.get(key).cloned()
    }
}

pub fn handle_request(store: &CropStore, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = request.uri().path();
    let key = path.strip_prefix("/crop/").unwrap_or("").trim_matches('/');
    if key.is_empty() {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Vec::new())
            .unwrap();
    }
    match store.get(key) {
        Some(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "image/jpeg")
            .header("Cache-Control", "no-store")
            .body(bytes)
            .unwrap(),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Vec::new())
            .unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_store_evicts_oldest_and_serves_jpeg() {
        let store = CropStore::default();
        for i in 0..20 {
            store.insert(format!("k{i}"), vec![0xFF, 0xD8, i as u8]);
        }
        assert!(store.get("k0").is_none());
        assert_eq!(store.get("k19").as_deref(), Some(&[0xFF, 0xD8, 19][..]));

        let req = Request::builder()
            .uri("http://freefall-img.localhost/crop/k19")
            .body(Vec::new())
            .unwrap();
        let resp = handle_request(&store, req);
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.body(), &[0xFF, 0xD8, 19]);
    }
}
