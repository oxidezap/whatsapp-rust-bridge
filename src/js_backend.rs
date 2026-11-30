//! JS storage backend adapter.
//!
//! Implements the `Backend` trait with JavaScript CRUD and atomic storage callbacks.
//!
//! - `get(store: string, key: string) -> Promise<Uint8Array | null>`
//! - `set(store: string, key: string, value: Uint8Array) -> Promise<void>`
//! - `delete(store: string, key: string) -> Promise<void>`
//!
//! Complex types (Device, AppStateSyncKey, HashState, etc.) are serialized as JSON bytes.

use std::collections::{HashMap, hash_map::Entry};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use async_trait::async_trait;
use bytes::Bytes;
use js_sys::{Promise, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use whatsapp_rust::wacore;
use whatsapp_rust::wacore::appstate::hash::HashState;
use whatsapp_rust::wacore::appstate::processor::AppStateMutationMAC;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::InMemoryBackend;
use whatsapp_rust::wacore::store::error::Result;
use whatsapp_rust::wacore::store::traits::*;
use whatsapp_rust::wacore::types::labels::LabelCommit;
use whatsapp_rust::waproto::protobuf::Message;

// ---------------------------------------------------------------------------
// Store name constants
// ---------------------------------------------------------------------------

const STORE_IDENTITY: &str = "identity";
const STORE_SESSION: &str = "session";
const STORE_PREKEY: &str = "prekey";
const STORE_SIGNED_PREKEY: &str = "signed_prekey";
const STORE_SENDER_KEY: &str = "sender_key";
const STORE_SYNC_KEY: &str = "sync_key";
const STORE_SYNC_VERSION: &str = "sync_version";
const STORE_MUTATION_MAC: &str = "mutation_mac";
const STORE_DEVICE: &str = "device";
const STORE_SENDER_KEY_DEVICES: &str = "sender_key_devices";
const STORE_LID_MAPPING: &str = "lid_mapping";
const STORE_BASE_KEY: &str = "base_key";
const STORE_DEVICE_LIST: &str = "device_list";
const STORE_TC_TOKEN: &str = "tc_token";
const STORE_SENT_MESSAGE: &str = "sent_message";
const STORE_MSG_SECRET: &str = "msg_secret";
const STORE_META: &str = "meta";
const META_SENT_MESSAGE_KEYS: &str = "sent_message_keys";
const META_MAX_PREKEY_ID: &str = "max_prekey_id";
const META_SIGNED_PREKEY_IDS: &str = "signed_prekey_ids";
const META_LATEST_SYNC_KEY_ID: &str = "latest_sync_key_id";
const META_SENDER_KEY_GROUPS: &str = "sender_key_groups";
const META_LID_LIST: &str = "lid_list";
const META_TC_TOKEN_JIDS: &str = "tc_token_jids";
const META_MSG_SECRET_KEYS: &str = "msg_secret_keys";
/// Self-index of mutation-MAC keys (`"<name>:<hex>"`) for hosts without enumeration.
const MUTATION_MAC_INDEX: &str = "mutation_mac_keys";
const DEVICE_RECORD: &str = "device";
const DEVICE_ACCOUNT: &str = "account";
const ALL_KEYS_PREFIX: &str = "";
const STORE_KEY_SEPARATOR: &str = ":";
const TIMESTAMP_PREFIX_LEN: usize = std::mem::size_of::<i64>();

/// Join store-key components with an exact-capacity allocation. Besides
/// avoiding formatting machinery on hot paths, exact capacity avoids carrying
/// spare allocation through batch and host-boundary calls.
#[inline]
fn compound_store_key<const N: usize>(parts: [&str; N]) -> String {
    let component_bytes = parts.iter().map(|part| part.len()).sum::<usize>();
    let separator_bytes = STORE_KEY_SEPARATOR
        .len()
        .saturating_mul(parts.len().saturating_sub(1));
    let mut key = String::with_capacity(component_bytes + separator_bytes);
    for (index, part) in parts.into_iter().enumerate() {
        if index != 0 {
            key.push_str(STORE_KEY_SEPARATOR);
        }
        key.push_str(part);
    }
    key
}

#[cfg(test)]
mod compound_store_key_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn joins_components_without_retaining_spare_capacity() {
        let key = compound_store_key(["chat", "sender", "message"]);
        assert_eq!(key, "chat:sender:message");
        assert_eq!(key.capacity(), key.len());
    }
}

/// View a slice of owned pairs as the borrowed `(key, value)` iterator
/// [`JsBackend::js_put_many`] takes, so a batch the core already holds crosses
/// without a `(String, Vec<u8>)` copy of itself being built first.
#[inline]
fn pair_refs<K, V>(entries: &[(K, V)]) -> impl Iterator<Item = (&K, &V)> + Clone {
    entries.iter().map(|(key, value)| (key, value))
}

/// Match a case-sensitive user only at a Signal namespace or device boundary.
#[inline]
fn signal_address_matches_user(address: &str, user: &str) -> bool {
    address
        .strip_prefix(user)
        .and_then(|rest| rest.as_bytes().first())
        .is_some_and(|separator| matches!(separator, b'@' | b':'))
}

/// Keep only exact-user addresses and avoid allocating duplicate shared strings.
fn collect_signal_address(addresses: &mut Vec<Arc<str>>, address: &str, user: &str) {
    if signal_address_matches_user(address, user)
        && !addresses.iter().any(|known| known.as_ref() == address)
    {
        addresses.push(Arc::from(address));
    }
}

// ---------------------------------------------------------------------------
// Public API: backend factory
// ---------------------------------------------------------------------------

/// Get a new InMemoryBackend instance (fallback when no JS store is provided).
pub(crate) fn new_in_memory_backend() -> Arc<dyn Backend> {
    Arc::new(InMemoryBackend::default())
}

include!("wasm_client/generated/storage.rs");
include!("wasm_client/generated/storage_crud.rs");

/// Create a JsBackend from JS callback handles. The batch/enumeration handles
/// are optional — when absent the backend falls back to per-key `set`/`delete`
/// and its self-maintained JSON meta-indexes.
///
pub(crate) fn new_js_backend(handles: JsBackendHandles) -> Arc<JsBackend> {
    Arc::new(JsBackend::new(handles))
}

// ---------------------------------------------------------------------------
// JsBackend struct
// ---------------------------------------------------------------------------

/// Storage backend that delegates all persistence to JavaScript callbacks.
pub struct JsBackend {
    commit_patch_fn: Option<js_sys::Function>,
    commit_snapshot_fn: Option<js_sys::Function>,
    touch_tc_token_fn: Option<js_sys::Function>,
    store_received_tc_token_fn: Option<js_sys::Function>,
    get_fn: js_sys::Function,
    set_fn: js_sys::Function,
    delete_fn: js_sys::Function,
    /// Optional batch/enumeration handles — present only when the JS host
    /// implements them. When absent, ops degrade to per-key handles and the
    /// self-maintained JSON meta-indexes.
    set_many_fn: Option<js_sys::Function>,
    delete_many_fn: Option<js_sys::Function>,
    get_many_fn: Option<js_sys::Function>,
    list_keys_fn: Option<js_sys::Function>,
    delete_prefix_fn: Option<js_sys::Function>,
    /// True when the host can enumerate a namespace (capabilities.enumerate +
    /// listKeys present). When true the core DROPS its hand-maintained key
    /// indexes and derives the key set from the store directly.
    has_enumerate: bool,
    /// True when the host implements deletePrefix (capabilities.prefixDelete).
    has_prefix_delete: bool,
    next_device_id: AtomicI32,
    /// In-memory cache of sent message keys — avoids O(n²) JSON re-serialization
    /// on every store_sent_message call. Loaded lazily on first access. Only
    /// used on the self-index path (`!has_enumerate`).
    sent_message_keys: async_lock::Mutex<Option<Vec<String>>>,
}

crate::wasm_send_sync!(JsBackend);

/// Bounds the rows materialized per JS call in read batches and expiry sweeps.
const SCAN_CHUNK: usize = 512;

type IndexedRows = Vec<(usize, Vec<u8>)>;

impl JsBackend {
    fn new(h: JsBackendHandles) -> Self {
        // A capability is only honored when its required method is actually
        // present, so a misdeclared host degrades safely instead of calling a
        // missing function.
        let has_enumerate = h.cap_enumerate && h.list_keys_fn.is_some();
        let has_prefix_delete = h.cap_prefix_delete && h.delete_prefix_fn.is_some();
        Self {
            commit_patch_fn: h.commit_patch_fn,
            commit_snapshot_fn: h.commit_snapshot_fn,
            touch_tc_token_fn: h.touch_tc_token_fn,
            store_received_tc_token_fn: h.store_received_tc_token_fn,
            get_fn: h.get_fn,
            set_fn: h.set_fn,
            delete_fn: h.delete_fn,
            set_many_fn: h.set_many_fn,
            delete_many_fn: h.delete_many_fn,
            get_many_fn: h.get_many_fn,
            list_keys_fn: h.list_keys_fn,
            delete_prefix_fn: h.delete_prefix_fn,
            has_enumerate,
            has_prefix_delete,
            next_device_id: AtomicI32::new(1),
            sent_message_keys: async_lock::Mutex::new(None),
        }
    }

    /// Get or lazily load the sent message keys list.
    async fn get_sent_keys(&self) -> Result<async_lock::MutexGuard<'_, Option<Vec<String>>>> {
        let mut guard = self.sent_message_keys.lock().await;
        if guard.is_none() {
            let keys: Vec<String> = self
                .js_get_json(STORE_META, META_SENT_MESSAGE_KEYS)
                .await?
                .unwrap_or_default();
            *guard = Some(keys);
        }
        Ok(guard)
    }

    /// Persist the in-memory key list to JS store.
    /// Only called during cleanup/expiration — never on the send hot path.
    async fn flush_sent_keys(&self, keys: &Vec<String>) -> Result<()> {
        self.js_set_json(STORE_META, META_SENT_MESSAGE_KEYS, keys)
            .await
    }

    // ── Backend entry points ───────────────────────────────────────────────

    async fn js_get(&self, store: &str, key: &str) -> Result<Option<Vec<u8>>> {
        self.js_get_raw(store, key).await
    }

    async fn js_set(&self, store: &str, key: &str, value: &[u8]) -> Result<()> {
        self.js_set_raw(store, key, value).await
    }

    async fn js_delete(&self, store: &str, key: &str) -> Result<()> {
        self.js_delete_raw(store, key).await
    }

    /// Persist a batch of `(key, value)` pairs, degrading to the per-key
    /// write-through primitive only when the host has no batch capability.
    ///
    /// The pairs stay borrowed from whatever the caller already holds, such as
    /// a `&[(Arc<str>, Bytes)]` handed down by the core, so nothing between
    /// that slice and the JS array is copied. The iterator is `Clone` because
    /// the fallback needs its own pass; cloning one is two words, and only the
    /// batch path is hot.
    async fn js_put_many<K, V, I>(&self, store: &str, entries: I) -> Result<()>
    where
        I: IntoIterator<Item = (K, V)> + Clone,
        K: AsRef<str>,
        V: AsRef<[u8]>,
    {
        if self.js_set_many_raw(store, entries.clone()).await? {
            return Ok(());
        }
        for (key, value) in entries {
            self.js_set_raw(store, key.as_ref(), value.as_ref()).await?;
        }
        Ok(())
    }

    async fn js_delete_many(&self, store: &str, keys: &[String]) -> Result<bool> {
        self.js_delete_many_raw(store, keys).await
    }

    async fn js_get_many(&self, store: &str, keys: &[String]) -> Result<Vec<(String, Vec<u8>)>> {
        self.js_get_many_raw(store, keys).await
    }

    // Share one poll implementation across the three storage traits in the release WASM.
    #[inline(never)]
    fn js_read_batch<'a>(
        &'a self,
        store: &'static str,
        keys: &'a [&str],
    ) -> wacore::runtime::BoxFuture<'a, Result<IndexedRows>> {
        Box::pin(async move {
            let mut values = Vec::new();
            let Some(callback) = &self.get_many_fn else {
                for (index, key) in keys.iter().enumerate() {
                    if let Some(value) = self.js_get(store, key).await? {
                        values.push((index, value));
                    }
                }
                return Ok(values);
            };

            for (chunk_index, chunk) in keys.chunks(SCAN_CHUNK).enumerate() {
                let mut requested = HashMap::with_capacity(chunk.len());
                let unique = js_sys::Array::new();
                for &key in chunk {
                    match requested.entry(key) {
                        Entry::Vacant(entry) => {
                            entry.insert((1, None));
                            unique.push(&key.into());
                        }
                        Entry::Occupied(mut entry) => entry.get_mut().0 += 1,
                    }
                }
                for (key, value) in Self::call_get_many(callback, store, unique).await? {
                    match requested.get_mut(key.as_str()) {
                        Some((_, slot @ None)) => *slot = Some(value),
                        _ => {
                            return Err(js_err_to_store_err(
                                "getMany",
                                JsValue::from_str("returned an unrequested or duplicate key"),
                            ));
                        }
                    }
                }

                let offset = chunk_index * SCAN_CHUNK;
                for (index, key) in chunk.iter().enumerate() {
                    let (remaining, slot) = requested.get_mut(key).expect("inserted request key");
                    *remaining -= 1;
                    let value = if *remaining == 0 {
                        slot.take()
                    } else {
                        slot.clone()
                    };
                    if let Some(value) = value {
                        values.push((offset + index, value));
                    }
                }
            }
            Ok(values)
        })
    }

    async fn js_list_keys(&self, store: &str, prefix: Option<&str>) -> Result<Vec<String>> {
        self.js_list_keys_raw(store, prefix).await
    }

    async fn js_delete_prefix(&self, store: &str, prefix: &str) -> Result<Option<u32>> {
        self.js_delete_prefix_raw(store, prefix).await
    }

    // ── JS call helpers ──────────────────────────────────────────────────

    async fn js_get_raw(&self, store: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let result = self
            .get_fn
            .call2(&JsValue::NULL, &store.into(), &key.into())
            .map_err(|e| js_err_to_store_err("get", e))?;

        let resolved = resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("get", e))?;

        if resolved.is_null() || resolved.is_undefined() {
            return Ok(None);
        }

        if let Some(arr) = resolved.dyn_ref::<Uint8Array>() {
            Ok(Some(crate::js_bytes::to_vec(arr)))
        } else {
            Ok(None)
        }
    }

    async fn js_set_raw(&self, store: &str, key: &str, value: &[u8]) -> Result<()> {
        let uint8 = Uint8Array::from(value);
        let result = self
            .set_fn
            .call3(&JsValue::NULL, &store.into(), &key.into(), &uint8.into())
            .map_err(|e| js_err_to_store_err("set", e))?;

        resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("set", e))?;

        Ok(())
    }

    async fn js_delete_raw(&self, store: &str, key: &str) -> Result<()> {
        let result = self
            .delete_fn
            .call2(&JsValue::NULL, &store.into(), &key.into())
            .map_err(|e| js_err_to_store_err("delete", e))?;

        resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("delete", e))?;

        Ok(())
    }

    /// Batch-write `(key, value)` pairs into one store via the host's `setMany`
    /// callback. Returns `Ok(true)` when the host provided `setMany` (the whole
    /// batch crossed the FFI boundary once); `Ok(false)` when no batch handle
    /// exists, so the caller must fall back to per-key `js_set`.
    ///
    /// Pairs arrive as references and are pushed into the JS array as they are
    /// walked, so a caller holding the values already allocates nothing here.
    #[cfg_attr(
        feature = "memory-profiling",
        tracing::instrument(name = "bridge.store.set_many_ffi", level = "trace", skip_all)
    )]
    async fn js_set_many_raw<K, V>(
        &self,
        store: &str,
        entries: impl IntoIterator<Item = (K, V)>,
    ) -> Result<bool>
    where
        K: AsRef<str>,
        V: AsRef<[u8]>,
    {
        let Some(f) = self.set_many_fn.as_ref() else {
            return Ok(false);
        };
        let arr = js_sys::Array::new();
        for (k, v) in entries {
            let tuple = js_sys::Array::new();
            tuple.push(&JsValue::from_str(k.as_ref()));
            let value = Uint8Array::from(v.as_ref());
            tuple.push(&value.into());
            arr.push(&tuple);
        }
        let result = f
            .call2(&JsValue::NULL, &store.into(), &arr.into())
            .map_err(|e| js_err_to_store_err("setMany", e))?;
        resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("setMany", e))?;
        Ok(true)
    }

    /// Batch-delete `keys` from one store via the host's `deleteMany` callback.
    /// Returns `Ok(true)` when handled in one crossing; `Ok(false)` when no
    /// batch handle exists, so the caller must fall back to per-key `js_delete`.
    async fn js_delete_many_raw(&self, store: &str, keys: &[String]) -> Result<bool> {
        let Some(f) = self.delete_many_fn.as_ref() else {
            return Ok(false);
        };
        let arr = js_sys::Array::new();
        for k in keys {
            arr.push(&JsValue::from_str(k));
        }
        let result = f
            .call2(&JsValue::NULL, &store.into(), &arr.into())
            .map_err(|e| js_err_to_store_err("deleteMany", e))?;
        resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("deleteMany", e))?;
        Ok(true)
    }

    /// Read many keys from one store in a single FFI crossing via `getMany`.
    /// Falls back to a per-key `js_get` loop when the host has no batch handle.
    /// Returns only FOUND entries (missing keys are omitted).
    async fn js_get_many_raw(
        &self,
        store: &str,
        keys: &[String],
    ) -> Result<Vec<(String, Vec<u8>)>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(callback) = self.get_many_fn.as_ref() {
            let arr = js_sys::Array::new();
            for key in keys {
                arr.push(&JsValue::from_str(key));
            }
            return Self::call_get_many(callback, store, arr).await;
        }
        let mut out = Vec::with_capacity(keys.len());
        for k in keys {
            if let Some(v) = self.js_get_raw(store, k).await? {
                out.push((k.clone(), v));
            }
        }
        Ok(out)
    }

    async fn call_get_many(
        callback: &js_sys::Function,
        store: &str,
        keys: js_sys::Array,
    ) -> Result<Vec<(String, Vec<u8>)>> {
        let len = keys.length() as usize;
        let result = callback
            .call2(&JsValue::NULL, &store.into(), &keys)
            .map_err(|error| js_err_to_store_err("getMany", error))?;
        let resolved = resolve_promise(result)
            .await
            .map_err(|error| js_err_to_store_err("getMany", error))?;
        parse_entry_array(resolved, "getMany", len)
    }

    /// Enumerate live keys in `store` (optionally prefix-filtered) via the
    /// host's `listKeys`. Only valid when `has_enumerate`; callers gate on it.
    async fn js_list_keys_raw(&self, store: &str, prefix: Option<&str>) -> Result<Vec<String>> {
        let f = self
            .list_keys_fn
            .as_ref()
            .ok_or_else(|| js_err_to_store_err("listKeys", JsValue::from_str("not available")))?;
        let prefix_arg = match prefix {
            Some(p) => JsValue::from_str(p),
            None => JsValue::UNDEFINED,
        };
        let result = f
            .call2(&JsValue::NULL, &store.into(), &prefix_arg)
            .map_err(|e| js_err_to_store_err("listKeys", e))?;
        let resolved = resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("listKeys", e))?;
        let arr: js_sys::Array = resolved
            .dyn_into()
            .map_err(|_| js_err_to_store_err("listKeys", JsValue::from_str("expected array")))?;
        // Strict parse: a non-string element means the host returned a
        // malformed key set. Silently dropping it would make the core believe a
        // live key is absent and prune it from the self-index, so FAIL instead.
        let mut out = Vec::with_capacity(arr.length() as usize);
        for v in arr.iter() {
            let key = v.as_string().ok_or_else(|| {
                js_err_to_store_err("listKeys", JsValue::from_str("non-string key in result"))
            })?;
            out.push(key);
        }
        Ok(out)
    }

    /// Delete every key in `store` starting with `prefix` via `deletePrefix`.
    /// Returns `Ok(Some(count))` when handled, `Ok(None)` when no handle exists
    /// (caller must fall back to enumerate-then-deleteMany).
    async fn js_delete_prefix_raw(&self, store: &str, prefix: &str) -> Result<Option<u32>> {
        let Some(f) = self.delete_prefix_fn.as_ref() else {
            return Ok(None);
        };
        let result = f
            .call2(&JsValue::NULL, &store.into(), &prefix.into())
            .map_err(|e| js_err_to_store_err("deletePrefix", e))?;
        let resolved = resolve_promise(result)
            .await
            .map_err(|e| js_err_to_store_err("deletePrefix", e))?;
        Ok(Some(resolved.as_f64().unwrap_or(0.0) as u32))
    }

    /// All keys currently in `store`. On the enumerate path this lists the
    /// store directly; otherwise it reads the hand-maintained JSON index under
    /// `STORE_META[meta_key]`. This is the single choke point that lets every
    /// `get_all_*` / `delete_expired_*` method share one code path across both
    /// host profiles.
    async fn all_keys(&self, store: &str, meta_key: &str) -> Result<Vec<String>> {
        if self.has_enumerate {
            self.js_list_keys(store, None).await
        } else {
            Ok(self
                .js_get_json(STORE_META, meta_key)
                .await?
                .unwrap_or_default())
        }
    }

    /// Whether the core must maintain the JSON meta index for this backend.
    /// True only when the host cannot enumerate.
    fn needs_self_index(&self) -> bool {
        !self.has_enumerate
    }

    /// Scan `keys` of a timestamp-prefixed store (i64 BE seconds prefix) in
    /// bounded chunks, classifying each into (expired victims, live survivors).
    /// Values are pulled via `js_get_many` SCAN_CHUNK at a time, so a large
    /// namespace never materializes every value at once. Keys already gone from
    /// the store fall out of both sets (so a survivors rewrite prunes them from
    /// the self-index); values shorter than the timestamp prefix are treated as
    /// corrupted victims.
    async fn scan_expired(
        &self,
        store: &str,
        keys: &[String],
        cutoff_timestamp: i64,
    ) -> Result<(Vec<String>, Vec<String>)> {
        let mut victims = Vec::new();
        let mut survivors = Vec::new();
        for chunk in keys.chunks(SCAN_CHUNK) {
            let found = self.js_get_many(store, chunk).await?;
            let map: std::collections::HashMap<&str, &Vec<u8>> =
                found.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for key in chunk {
                match map.get(key.as_str()) {
                    Some(data) if data.len() >= TIMESTAMP_PREFIX_LEN => {
                        let ts = i64::from_be_bytes(
                            data[..TIMESTAMP_PREFIX_LEN]
                                .try_into()
                                .unwrap_or([0; TIMESTAMP_PREFIX_LEN]),
                        );
                        if ts < cutoff_timestamp {
                            victims.push(key.clone());
                        } else {
                            survivors.push(key.clone());
                        }
                    }
                    Some(_) => victims.push(key.clone()),
                    None => {}
                }
            }
        }
        Ok((victims, survivors))
    }

    /// Re-read `victims` immediately before deletion and split them into
    /// `(still_expired, revived)`. A `revived` key gained a fresh timestamp
    /// (a concurrent `put` between classification and now) and MUST NOT be
    /// deleted — nor dropped from the self-index. This narrows the
    /// scan→delete TOCTOU window to the gap between this re-read and the
    /// delete (the smallest achievable without a store-level compare-and-delete
    /// primitive). Bounded by `victims.len()` (small in steady state).
    async fn confirm_expired(
        &self,
        store: &str,
        victims: Vec<String>,
        cutoff_timestamp: i64,
    ) -> Result<(Vec<String>, Vec<String>)> {
        if victims.is_empty() {
            return Ok((victims, Vec::new()));
        }
        let mut still = Vec::new();
        let mut revived = Vec::new();
        for chunk in victims.chunks(SCAN_CHUNK) {
            let found = self.js_get_many(store, chunk).await?;
            let map: std::collections::HashMap<&str, &Vec<u8>> =
                found.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for key in chunk {
                match map.get(key.as_str()) {
                    Some(data) if data.len() >= TIMESTAMP_PREFIX_LEN => {
                        let ts = i64::from_be_bytes(
                            data[..TIMESTAMP_PREFIX_LEN]
                                .try_into()
                                .unwrap_or([0; TIMESTAMP_PREFIX_LEN]),
                        );
                        if ts < cutoff_timestamp {
                            still.push(key.clone());
                        } else {
                            revived.push(key.clone());
                        }
                    }
                    // Corrupt → still delete. Missing → already gone (neither).
                    Some(_) => still.push(key.clone()),
                    None => {}
                }
            }
        }
        Ok((still, revived))
    }

    // ── Serialization helpers ────────────────────────────────────────────

    async fn js_get_json<T: serde::de::DeserializeOwned>(
        &self,
        store: &str,
        key: &str,
    ) -> Result<Option<T>> {
        self.js_get(store, key)
            .await?
            .map(|bytes| Self::decode_json(&bytes, store, key))
            .transpose()
    }

    /// Keep the namespace and key attached to failures in single and batch reads.
    fn decode_json<T: serde::de::DeserializeOwned>(
        bytes: &[u8],
        store: &str,
        key: &str,
    ) -> Result<T> {
        serde_json::from_slice(bytes).map_err(|source| {
            wacore::store::error::StoreError::Serialization(Box::new(JsonStoreError {
                op: "deserialize",
                store: store.into(),
                key: key.into(),
                source,
            }))
        })
    }

    async fn js_set_json<T: serde::Serialize>(
        &self,
        store: &str,
        key: &str,
        value: &T,
    ) -> Result<()> {
        let bytes = Self::encode_json(value, store, key)?;
        self.js_set(store, key, &bytes).await
    }

    fn encode_json<T: serde::Serialize>(value: &T, store: &str, key: &str) -> Result<Vec<u8>> {
        serde_json::to_vec(value).map_err(|source| {
            wacore::store::error::StoreError::Serialization(Box::new(JsonStoreError {
                op: "serialize",
                store: store.into(),
                key: key.into(),
                source,
            }))
        })
    }

    fn mutation_mac_entries(name: &str, macs: &[AppStateMutationMAC]) -> js_sys::Array {
        let entries = js_sys::Array::new();
        for mac in macs {
            let pair = js_sys::Array::new();
            pair.push(&format!("{name}:{}", to_hex(&mac.index_mac)).into());
            pair.push(&Uint8Array::from(mac.value_mac.as_slice()));
            entries.push(&pair);
        }
        entries
    }
}

// ---------------------------------------------------------------------------
// SignalStore
// ---------------------------------------------------------------------------

generated_signal_store! {


    async fn get_sessions_batch(&self, addresses: &[Arc<str>]) -> Result<Vec<(Arc<str>, Bytes)>> {
        let keys: Vec<_> = addresses.iter().map(AsRef::as_ref).collect();
        Ok(self
            .js_read_batch(STORE_SESSION, &keys)
            .await?
            .into_iter()
            .map(|(index, value)| (Arc::clone(&addresses[index]), Bytes::from(value)))
            .collect())
    }

    async fn load_identity(&self, address: &str) -> Result<Option<[u8; 32]>> {
        match self.js_get(STORE_IDENTITY, address).await? {
            Some(bytes) => Ok(Some(bytes.try_into().map_err(|v: Vec<u8>| {
                wacore::store::error::StoreError::Validation(format!(
                    "identity key for {address} has invalid length {}",
                    v.len()
                ))
            })?)),
            None => Ok(None),
        }
    }

    /// Recover durable addresses across all Signal namespaces, including sender tracking.
    /// Enumeration must cover historical state; unsupported hosts fail closed.
    async fn get_signal_addresses_for_user(&self, user: &str) -> Result<Vec<Arc<str>>> {
        let mut addresses = Vec::<Arc<str>>::new();
        if self.has_enumerate {
            for store in [STORE_SESSION, STORE_IDENTITY, STORE_SENDER_KEY_DEVICES] {
                let keys = self.js_list_keys(store, (store != STORE_SENDER_KEY_DEVICES).then_some(user)).await?;
                if store == STORE_SENDER_KEY_DEVICES {
                    for chunk in keys.chunks(SCAN_CHUNK) {
                        for (group, bytes) in self.js_get_many(store, chunk).await? {
                            let devices: Vec<(String, bool)> = Self::decode_json(&bytes, store, &group)?;
                            for (address, _) in devices {
                                collect_signal_address(&mut addresses, &address, user);
                            }
                        }
                    }
                } else {
                    for address in keys {
                        collect_signal_address(&mut addresses, &address, user);
                    }
                }
            }
        } else {
            // An index of new writes cannot account for state predating this adapter.
            return Err(wacore::store::error::StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "identity recovery requires listKeys with capabilities.enumerate",
            )));
        }
        Ok(addresses)
    }

    async fn has_signal_state_for_user(&self, user: &str) -> Result<bool> {
        // Non-enumerating stores cannot prove absence, so preserve the trait's
        // conservative answer. Enumerating stores can avoid the core's full
        // PN->LID device scan without baking any address range into the bridge.
        if !self.has_enumerate {
            return Ok(true);
        }

        for store in [STORE_SESSION, STORE_IDENTITY] {
            if self
                .js_list_keys(store, Some(user))
                .await?
                .iter()
                .any(|address| signal_address_matches_user(address, user))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn load_prekeys_batch(&self, ids: &[u32]) -> Result<Vec<(u32, Bytes)>> {
        let keys = ids.iter().map(u32::to_string).collect::<Vec<_>>();
        self.js_get_many(STORE_PREKEY, &keys)
            .await?
            .into_iter()
            .map(|(id, record)| {
                id.parse::<u32>()
                    .map(|id| (id, Bytes::from(record)))
                    .map_err(|_| {
                        wacore::store::error::StoreError::Validation(format!(
                            "pre-key store returned a non-numeric id: {id}"
                        ))
                    })
            })
            .collect()
    }

    async fn mark_prekeys_uploaded(&self, _ids: &[u32]) -> Result<()> {
        // Like InMemoryBackend: no per-row uploaded flag (store_prekey ignores
        // it); the upload window lives in the Device watermarks. The contract
        // that matters — never resurrecting deleted rows — holds trivially.
        Ok(())
    }

    async fn get_max_prekey_id(&self) -> Result<u32> {
        match self.js_get(STORE_META, META_MAX_PREKEY_ID).await? {
            Some(bytes) => {
                let s = String::from_utf8(bytes).unwrap_or_default();
                Ok(s.parse::<u32>().unwrap_or(0))
            }
            None => Ok(0),
        }
    }

    async fn store_prekeys_batch(&self, keys: &[(u32, Bytes)], uploaded: bool) -> Result<()> {
        let _ = uploaded;
        // A pre-key id has no `&str` form of its own, so the key is rendered
        // per entry; the record itself still crosses straight from the core's
        // slice.
        self.js_put_many(
            STORE_PREKEY,
            keys.iter().map(|(id, record)| (id.to_string(), record)),
        )
        .await?;
        let max_id = keys
            .iter()
            .map(|(id, _)| *id)
            .max()
            .unwrap_or_default()
            .max(self.get_max_prekey_id().await?);
        self.js_set(
            STORE_META,
            META_MAX_PREKEY_ID,
            max_id.to_string().as_bytes(),
        )
        .await?;
        Ok(())
    }

    async fn store_signed_prekey(&self, id: u32, record: &[u8]) -> Result<()> {
        self.js_set(STORE_SIGNED_PREKEY, &id.to_string(), record)
            .await?;
        if self.needs_self_index() {
            let mut ids = self.get_signed_prekey_ids().await?;
            if !ids.contains(&id) {
                ids.push(id);
                self.js_set_json(STORE_META, META_SIGNED_PREKEY_IDS, &ids)
                    .await?;
            }
        }
        Ok(())
    }

    async fn load_all_signed_prekeys(&self) -> Result<Vec<(u32, Vec<u8>)>> {
        let ids = self.get_signed_prekey_ids().await?;
        let mut result = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(record) = self.load_signed_prekey(id).await? {
                result.push((id, record));
            }
        }
        Ok(result)
    }

    async fn remove_signed_prekey(&self, id: u32) -> Result<()> {
        self.js_delete(STORE_SIGNED_PREKEY, &id.to_string()).await?;
        if self.needs_self_index() {
            let mut ids = self.get_signed_prekey_ids().await?;
            ids.retain(|&i| i != id);
            self.js_set_json(STORE_META, META_SIGNED_PREKEY_IDS, &ids)
                .await?;
        }
        Ok(())
    }

}

impl JsBackend {
    async fn get_signed_prekey_ids(&self) -> Result<Vec<u32>> {
        if self.has_enumerate {
            // Derive ids from the store's keys (id.to_string()) directly.
            let keys = self.js_list_keys(STORE_SIGNED_PREKEY, None).await?;
            Ok(keys.iter().filter_map(|k| k.parse::<u32>().ok()).collect())
        } else {
            Ok(self
                .js_get_json::<Vec<u32>>(STORE_META, META_SIGNED_PREKEY_IDS)
                .await?
                .unwrap_or_default())
        }
    }
}

// ---------------------------------------------------------------------------
// AppSyncStore
// ---------------------------------------------------------------------------

generated_app_sync_store! {


    async fn set_sync_key(&self, key_id: &[u8], key: AppStateSyncKey) -> Result<()> {
        let hex_id = to_hex(key_id);
        self.js_set_json(STORE_SYNC_KEY, &hex_id, &key).await?;
        self.js_set(STORE_META, META_LATEST_SYNC_KEY_ID, key_id)
            .await
    }

    async fn put_mutation_macs(
        &self,
        name: &str,
        _version: u64,
        mutations: &[AppStateMutationMAC],
    ) -> Result<()> {
        let mut keys = Vec::with_capacity(mutations.len());
        for m in mutations {
            let key = format!("{}:{}", name, to_hex(&m.index_mac));
            self.js_set(STORE_MUTATION_MAC, &key, &m.value_mac).await?;
            keys.push(key);
        }
        // Track the keys so clear_mutation_macs can enumerate them on hosts that
        // can't list a namespace (mirrors sender_key_groups).
        if self.needs_self_index() && !keys.is_empty() {
            let mut idx: Vec<String> = self
                .js_get_json(STORE_META, MUTATION_MAC_INDEX)
                .await?
                .unwrap_or_default();
            let seen: std::collections::HashSet<&str> = idx.iter().map(String::as_str).collect();
            let mut fresh: Vec<String> = Vec::new();
            for key in keys {
                // Linear intra-batch dedup: `fresh` is batch-sized, and this
                // avoids a second owned HashSet of the whole index.
                if !seen.contains(key.as_str()) && !fresh.contains(&key) {
                    fresh.push(key);
                }
            }
            drop(seen);
            if !fresh.is_empty() {
                idx.extend(fresh);
                self.js_set_json(STORE_META, MUTATION_MAC_INDEX, &idx)
                    .await?;
            }
        }
        Ok(())
    }

    async fn commit_patch(&self, name: &str, state: HashState, removed_index_macs: &[Vec<u8>], added: &[AppStateMutationMAC]) -> Result<()> {
        let callback = self.commit_patch_fn.as_ref().ok_or_else(|| js_err_to_store_err("commitPatch", JsValue::from_str("host must provide atomic commitPatch")))?;
        let state = Self::encode_json(&state, STORE_SYNC_VERSION, name)?;
        let removed = js_sys::Array::new();
        for mac in removed_index_macs { removed.push(&format!("{name}:{}",to_hex(mac)).into()); }
        let additions = Self::mutation_mac_entries(name, added);
        let args = js_sys::Array::new();
        args.push(&name.into()); args.push(&js_sys::Uint8Array::from(state.as_slice()));
        args.push(&removed); args.push(&additions); args.push(&self.needs_self_index().into());
        let result = callback.apply(&JsValue::NULL, &args).map_err(|error|js_err_to_store_err("commitPatch",error))?;
        resolve_promise(result).await.map_err(|error|js_err_to_store_err("commitPatch",error))?;
        Ok(())
    }

    async fn commit_snapshot_with_labels(
        &self,
        name: &str,
        state: HashState,
        mutation_macs: &[AppStateMutationMAC],
        _label_commit: Option<LabelCommit<'_>>,
    ) -> Result<()> {
        // The JS backend has no materialized label projection.
        let callback = self.commit_snapshot_fn.as_ref().ok_or_else(|| {
            js_err_to_store_err("commitSnapshot", JsValue::from_str("host must provide atomic commitSnapshot"))
        })?;
        let state = Self::encode_json(&state, STORE_SYNC_VERSION, name)?;
        let args = js_sys::Array::new();
        args.push(&name.into());
        args.push(&Uint8Array::from(state.as_slice()));
        args.push(&Self::mutation_mac_entries(name, mutation_macs));
        args.push(&self.needs_self_index().into());
        let result = callback.apply(&JsValue::NULL, &args)
            .map_err(|error| js_err_to_store_err("commitSnapshot", error))?;
        resolve_promise(result).await
            .map_err(|error| js_err_to_store_err("commitSnapshot", error))?;
        Ok(())
    }

    async fn get_mutation_mac(&self, name: &str, index_mac: &[u8]) -> Result<Option<Vec<u8>>> {
        let key = format!("{}:{}", name, to_hex(index_mac));
        self.js_get(STORE_MUTATION_MAC, &key).await
    }

    async fn get_mutation_macs(
        &self,
        name: &str,
        index_macs: &[[u8; 32]],
    ) -> Result<HashMap<[u8; 32], Vec<u8>>> {
        let mut macs = HashMap::new();
        for chunk in index_macs.chunks(SCAN_CHUNK) {
            let keys: Vec<_> = chunk
                .iter()
                .map(|mac| format!("{}:{}", name, to_hex(mac)))
                .collect();
            let key_refs: Vec<_> = keys.iter().map(String::as_str).collect();
            for (index, value) in self.js_read_batch(STORE_MUTATION_MAC, &key_refs).await? {
                macs.insert(chunk[index], value);
            }
        }
        Ok(macs)
    }

    async fn delete_mutation_macs(&self, name: &str, index_macs: &[Vec<u8>]) -> Result<()> {
        for im in index_macs {
            let key = format!("{}:{}", name, to_hex(im));
            self.js_delete(STORE_MUTATION_MAC, &key).await?;
        }
        // Keep the self-index in step with the deletions.
        if self.needs_self_index() && !index_macs.is_empty() {
            let mut idx: Vec<String> = self
                .js_get_json(STORE_META, MUTATION_MAC_INDEX)
                .await?
                .unwrap_or_default();
            if !idx.is_empty() {
                let removing: std::collections::HashSet<String> = index_macs
                    .iter()
                    .map(|im| format!("{}:{}", name, to_hex(im)))
                    .collect();
                let before = idx.len();
                idx.retain(|k| !removing.contains(k));
                if idx.len() != before {
                    self.js_set_json(STORE_META, MUTATION_MAC_INDEX, &idx)
                        .await?;
                }
            }
        }
        Ok(())
    }

    async fn clear_mutation_macs(&self, name: &str) -> Result<()> {
        // Drop every mutation MAC for this collection on snapshot re-sync so the MAC
        // store is rebuilt from the snapshot. Keys are "<name>:<hex(index_mac)>"; the
        // trailing ':' scopes deletion to this exact collection (so "regular" can't
        // also wipe "regular_high"). Mirrors clear_all_sender_key_devices: a native
        // prefix delete when the host has one, else enumerate (listKeys on enumerate
        // hosts, the self-index otherwise) and delete the collection's keys.
        // Known migration gap: on self-index hosts, MACs stored before the index
        // existed are invisible here (they were never cleared pre-#766 either).
        let prefix = format!("{name}:");
        if !(self.has_prefix_delete
            && self
                .js_delete_prefix(STORE_MUTATION_MAC, &prefix)
                .await?
                .is_some())
        {
            let keys: Vec<String> = self
                .all_keys(STORE_MUTATION_MAC, MUTATION_MAC_INDEX)
                .await?
                .into_iter()
                .filter(|k| k.starts_with(&prefix))
                .collect();
            if !keys.is_empty() && !self.js_delete_many(STORE_MUTATION_MAC, &keys).await? {
                for k in &keys {
                    self.js_delete(STORE_MUTATION_MAC, k).await?;
                }
            }
        }
        // Drop the cleared keys from the self-index; delete the meta key when
        // nothing remains (mirrors clear_all_sender_key_devices), skip the
        // write when nothing matched.
        if self.needs_self_index() {
            let idx: Vec<String> = self
                .js_get_json(STORE_META, MUTATION_MAC_INDEX)
                .await?
                .unwrap_or_default();
            let before = idx.len();
            let remaining: Vec<String> = idx
                .into_iter()
                .filter(|k| !k.starts_with(&prefix))
                .collect();
            if remaining.is_empty() {
                if before != 0 {
                    self.js_delete(STORE_META, MUTATION_MAC_INDEX).await?;
                }
            } else if remaining.len() != before {
                self.js_set_json(STORE_META, MUTATION_MAC_INDEX, &remaining)
                    .await?;
            }
        }
        Ok(())
    }

}

// ---------------------------------------------------------------------------
// ProtocolStore
// ---------------------------------------------------------------------------

generated_protocol_store! {

    async fn get_devices_batch(&self, users: &[&str]) -> Result<Vec<DeviceListRecord>> {
        if self.get_many_fn.is_none() {
            let mut records = Vec::new();
            for user in users {
                if let Some(record) = self.get_devices(user).await? {
                    records.push(record);
                }
            }
            return Ok(records);
        }
        self.js_read_batch(STORE_DEVICE_LIST, users)
            .await?
            .into_iter()
            .map(|(index, value)| Self::decode_json(&value, STORE_DEVICE_LIST, users[index]))
            .collect()
    }

    // --- Sender Key Device Tracking ---

    async fn get_sender_key_devices(&self, group_jid: &str) -> Result<Vec<(String, bool)>> {
        Ok(self
            .js_get_json(STORE_SENDER_KEY_DEVICES, group_jid)
            .await?
            .unwrap_or_default())
    }

    async fn set_sender_key_status(&self, group_jid: &str, entries: &[(&str, bool)]) -> Result<()> {
        let mut devices: Vec<(String, bool)> = self.get_sender_key_devices(group_jid).await?;
        for &(jid, status) in entries {
            if let Some(existing) = devices.iter_mut().find(|(j, _)| j == jid) {
                existing.1 = status;
            } else {
                devices.push((jid.to_string(), status));
            }
        }
        self.js_set_json(STORE_SENDER_KEY_DEVICES, group_jid, &devices)
            .await?;
        // Track group JID so clear_all can enumerate them — only needed when the
        // host can't list the STORE_SENDER_KEY_DEVICES namespace itself.
        if self.needs_self_index() {
            let mut groups: Vec<String> = self
                .js_get_json(STORE_META, META_SENDER_KEY_GROUPS)
                .await?
                .unwrap_or_default();
            if !groups.iter().any(|g| g == group_jid) {
                groups.push(group_jid.to_string());
                self.js_set_json(STORE_META, META_SENDER_KEY_GROUPS, &groups)
                    .await?;
            }
        }
        Ok(())
    }

    async fn clear_sender_key_devices(&self, group_jid: &str) -> Result<()> {
        self.js_delete(STORE_SENDER_KEY_DEVICES, group_jid).await?;
        if self.needs_self_index() {
            // Remove from tracking list
            let mut groups: Vec<String> = self
                .js_get_json(STORE_META, META_SENDER_KEY_GROUPS)
                .await?
                .unwrap_or_default();
            if let Some(pos) = groups.iter().position(|g| g == group_jid) {
                groups.swap_remove(pos);
                self.js_set_json(STORE_META, META_SENDER_KEY_GROUPS, &groups)
                    .await?;
            }
        }
        Ok(())
    }

    async fn delete_sender_key_device_rows(&self, device_jids: &[&str]) -> Result<()> {
        if device_jids.is_empty() {
            return Ok(());
        }
        let targets: std::collections::HashSet<&str> = device_jids.iter().copied().collect();
        let groups = self
            .all_keys(STORE_SENDER_KEY_DEVICES, META_SENDER_KEY_GROUPS)
            .await?;
        for group in &groups {
            let mut devices: Vec<(String, bool)> = self
                .js_get_json(STORE_SENDER_KEY_DEVICES, group)
                .await?
                .unwrap_or_default();
            let before = devices.len();
            devices.retain(|(jid, _)| !targets.contains(jid.as_str()));
            if devices.len() != before {
                self.js_set_json(STORE_SENDER_KEY_DEVICES, group, &devices)
                    .await?;
            }
        }
        Ok(())
    }

    async fn clear_all_sender_key_devices(&self) -> Result<()> {
        // The STORE_SENDER_KEY_DEVICES namespace holds only per-group rows, so a
        // whole-namespace prefix delete clears everything when available.
        if !(self.has_prefix_delete
            && self
                .js_delete_prefix(STORE_SENDER_KEY_DEVICES, ALL_KEYS_PREFIX)
                .await?
                .is_some())
        {
            let groups = self
                .all_keys(STORE_SENDER_KEY_DEVICES, META_SENDER_KEY_GROUPS)
                .await?;
            if !groups.is_empty()
                && !self
                    .js_delete_many(STORE_SENDER_KEY_DEVICES, &groups)
                    .await?
            {
                for group in &groups {
                    self.js_delete(STORE_SENDER_KEY_DEVICES, group).await?;
                }
            }
        }
        if self.needs_self_index() {
            self.js_delete(STORE_META, META_SENDER_KEY_GROUPS).await?;
        }
        Ok(())
    }

    async fn get_pn_mapping(&self, phone: &str) -> Result<Option<LidPnMappingEntry>> {
        match self
            .js_get(STORE_LID_MAPPING, &format!("pn:{phone}"))
            .await?
        {
            Some(lid_bytes) => {
                let lid = String::from_utf8(lid_bytes).unwrap_or_default();
                self.get_lid_mapping(&lid).await
            }
            None => Ok(None),
        }
    }

    async fn put_lid_mapping(&self, entry: &LidPnMappingEntry) -> Result<()> {
        // Remove stale reverse entry if phone number changed
        if let Some(old_entry) = self.get_lid_mapping(&entry.lid).await?
            && old_entry.phone_number != entry.phone_number
        {
            self.js_delete(STORE_LID_MAPPING, &format!("pn:{}", old_entry.phone_number))
                .await?;
        }
        // Forward mapping (lid -> entry)
        self.js_set_json(STORE_LID_MAPPING, &format!("lid:{}", entry.lid), entry)
            .await?;
        // Reverse mapping (pn -> lid)
        self.js_set(
            STORE_LID_MAPPING,
            &format!("pn:{}", entry.phone_number),
            entry.lid.as_bytes(),
        )
        .await?;
        // `lid_list` tracks bare lids for get_all; only needed when the host
        // can't enumerate the `lid:`-prefixed keys itself.
        if self.needs_self_index() {
            let mut lids: Vec<String> = self
                .js_get_json(STORE_META, META_LID_LIST)
                .await?
                .unwrap_or_default();
            if !lids.contains(&entry.lid) {
                lids.push(entry.lid.clone());
                self.js_set_json(STORE_META, META_LID_LIST, &lids).await?;
            }
        }
        Ok(())
    }

    async fn get_all_lid_mappings(&self) -> Result<Vec<LidPnMappingEntry>> {
        // Enumerate the `lid:`-prefixed keys directly, or fall back to the
        // bare-lid index. Either way, resolve each via get_lid_mapping.
        let lids: Vec<String> = if self.has_enumerate {
            self.js_list_keys(STORE_LID_MAPPING, Some("lid:"))
                .await?
                .into_iter()
                .filter_map(|k| k.strip_prefix("lid:").map(str::to_string))
                .collect()
        } else {
            self.js_get_json(STORE_META, META_LID_LIST)
                .await?
                .unwrap_or_default()
        };
        let mut result = Vec::with_capacity(lids.len());
        for lid in lids {
            if let Some(entry) = self.get_lid_mapping(&lid).await? {
                result.push(entry);
            }
        }
        Ok(result)
    }

    async fn touch_tc_token_sender_timestamp(&self, jid: &str, sender_timestamp: i64) -> Result<()> {
        let callback = self.touch_tc_token_fn.as_ref().ok_or_else(|| js_err_to_store_err("touchTcTokenSenderTimestamp",JsValue::from_str("host must provide atomic token merging")))?;
        let result = callback.call2(&JsValue::NULL,&jid.into(),&sender_timestamp.to_string().into()).map_err(|error|js_err_to_store_err("touchTcTokenSenderTimestamp",error))?;
        resolve_promise(result).await.map_err(|error|js_err_to_store_err("touchTcTokenSenderTimestamp",error))?;
        Ok(())
    }

    async fn store_received_tc_token(&self, jid: &str, token: &[u8], token_timestamp: i64) -> Result<()> {
        let callback = self.store_received_tc_token_fn.as_ref().ok_or_else(|| js_err_to_store_err("storeReceivedTcToken",JsValue::from_str("host must provide atomic token merging")))?;
        let result = callback.call3(&JsValue::NULL,&jid.into(),&js_sys::Uint8Array::from(token),&token_timestamp.to_string().into()).map_err(|error|js_err_to_store_err("storeReceivedTcToken",error))?;
        resolve_promise(result).await.map_err(|error|js_err_to_store_err("storeReceivedTcToken",error))?;
        Ok(())
    }

    async fn put_tc_token(&self, jid: &str, entry: &TcTokenEntry) -> Result<()> {
        self.js_set_json(STORE_TC_TOKEN, jid, entry).await?;
        let mut jids: Vec<String> = self
            .js_get_json(STORE_META, META_TC_TOKEN_JIDS)
            .await?
            .unwrap_or_default();
        if !jids.iter().any(|j| j == jid) {
            jids.push(jid.to_string());
            self.js_set_json(STORE_META, META_TC_TOKEN_JIDS, &jids)
                .await?;
        }
        Ok(())
    }

    async fn delete_tc_token(&self, jid: &str) -> Result<()> {
        self.js_delete(STORE_TC_TOKEN, jid).await?;
        let mut jids: Vec<String> = self
            .js_get_json(STORE_META, META_TC_TOKEN_JIDS)
            .await?
            .unwrap_or_default();
        jids.retain(|j| j != jid);
        self.js_set_json(STORE_META, META_TC_TOKEN_JIDS, &jids)
            .await
    }

    async fn get_all_tc_token_jids(&self) -> Result<Vec<String>> {
        Ok(self
            .js_get_json(STORE_META, META_TC_TOKEN_JIDS)
            .await?
            .unwrap_or_default())
    }

    async fn delete_expired_tc_tokens(&self, token_cutoff: i64, sender_cutoff: i64) -> Result<u32> {
        let jids = self.get_all_tc_token_jids().await?;
        let mut deleted = 0u32;
        let mut remaining_jids = Vec::new();
        for jid in jids {
            if let Some(entry) = self
                .js_get_json::<TcTokenEntry>(STORE_TC_TOKEN, &jid)
                .await?
            {
                let token_live = !entry.token.is_empty() && entry.token_timestamp >= token_cutoff;
                let sender_live = entry
                    .sender_timestamp
                    .is_some_and(|timestamp| timestamp >= sender_cutoff);
                if !token_live && !sender_live {
                    self.js_delete(STORE_TC_TOKEN, &jid).await?;
                    deleted += 1;
                } else {
                    remaining_jids.push(jid);
                }
            }
        }
        self.js_set_json(STORE_META, META_TC_TOKEN_JIDS, &remaining_jids)
            .await?;
        Ok(deleted)
    }

    // --- Sent Message Store ---

    #[cfg_attr(
        feature = "memory-profiling",
        tracing::instrument(name = "bridge.store.sent_message", level = "trace", skip_all)
    )]
    async fn store_sent_message(
        &self,
        chat_jid: &str,
        message_id: &str,
        payload: &[u8],
    ) -> Result<()> {
        let key = compound_store_key([chat_jid, message_id]);
        let now = wacore::time::now_secs();
        let mut data = Vec::with_capacity(TIMESTAMP_PREFIX_LEN + payload.len());
        data.extend_from_slice(&now.to_be_bytes());
        data.extend_from_slice(payload);
        self.js_set(STORE_SENT_MESSAGE, &key, &data).await?;

        // Self-index path keeps an in-memory key list (no serialization on the
        // hot path; flushed only on expiry). Enumerate-capable hosts skip it and
        // derive the key set from the store at expiry time.
        if self.needs_self_index() {
            let mut guard = self.get_sent_keys().await?;
            if let Some(ref mut keys) = *guard {
                keys.push(key);
            }
        }
        Ok(())
    }

    async fn take_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        let key = compound_store_key([chat_jid, message_id]);

        // Fetch and delete from store WITHOUT holding the mutex
        let data = match self.js_get(STORE_SENT_MESSAGE, &key).await? {
            Some(data) if data.len() > TIMESTAMP_PREFIX_LEN => data,
            _ => return Ok(None),
        };
        self.js_delete(STORE_SENT_MESSAGE, &key).await?;

        // Brief lock to update in-memory index (self-index path only).
        if self.needs_self_index() {
            let mut guard = self.sent_message_keys.lock().await;
            if let Some(ref mut keys) = *guard {
                keys.retain(|k| k != &key);
            }
        }

        // Skip the timestamp prefix.
        Ok(Some(data[TIMESTAMP_PREFIX_LEN..].to_vec()))
    }

    async fn delete_expired_sent_messages(&self, cutoff_timestamp: i64) -> Result<u32> {
        // Enumerate-capable hosts: list the namespace and scan in bounded
        // chunks — no in-memory index to maintain.
        if self.has_enumerate {
            let keys = self.js_list_keys(STORE_SENT_MESSAGE, None).await?;
            let (victims, _survivors) = self
                .scan_expired(STORE_SENT_MESSAGE, &keys, cutoff_timestamp)
                .await?;
            // Re-validate right before delete so a concurrently-rewritten entry
            // (fresh timestamp) isn't deleted. No self-index on this path, so
            // we only need the still-expired set.
            let (victims, _revived) = self
                .confirm_expired(STORE_SENT_MESSAGE, victims, cutoff_timestamp)
                .await?;
            if !victims.is_empty() && !self.js_delete_many(STORE_SENT_MESSAGE, &victims).await? {
                for key in &victims {
                    self.js_delete(STORE_SENT_MESSAGE, key).await?;
                }
            }
            return Ok(victims.len() as u32);
        }

        let mut guard = self.get_sent_keys().await?;
        let keys = match guard.as_mut() {
            Some(k) => k,
            None => return Ok(0),
        };

        let mut deleted = 0u32;
        // Collect indices to remove in reverse order to avoid shifting
        let mut to_remove = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            match self.js_get(STORE_SENT_MESSAGE, key).await {
                Ok(Some(data)) if data.len() >= TIMESTAMP_PREFIX_LEN => {
                    let ts = i64::from_be_bytes(
                        data[..TIMESTAMP_PREFIX_LEN]
                            .try_into()
                            .unwrap_or([0; TIMESTAMP_PREFIX_LEN]),
                    );
                    if ts < cutoff_timestamp {
                        self.js_delete(STORE_SENT_MESSAGE, key).await?;
                        to_remove.push(i);
                        deleted += 1;
                    }
                }
                Ok(None) => {
                    // Key in index but not on disk — stale entry, remove
                    to_remove.push(i);
                }
                Ok(Some(_)) => {
                    // Data too short — corrupted, remove
                    self.js_delete(STORE_SENT_MESSAGE, key).await?;
                    to_remove.push(i);
                }
                Err(e) => {
                    log::warn!("Failed to check sent message {key}: {e}");
                    // Keep the key — don't lose it on transient errors
                }
            }
        }

        // Remove in reverse order to preserve indices
        for i in to_remove.into_iter().rev() {
            keys.swap_remove(i);
        }

        self.flush_sent_keys(keys).await?;
        Ok(deleted)
    }

}

// ---------------------------------------------------------------------------
// MsgSecretStore
// ---------------------------------------------------------------------------

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
impl MsgSecretStore for JsBackend {
    async fn put_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
        secret: &[u8; wacore::reporting_token::MESSAGE_SECRET_SIZE],
    ) -> Result<()> {
        let key = compound_store_key([chat, sender, msg_id]);
        // The BE timestamp prefix powers delete_expired_msg_secrets.
        let now = wacore::time::now_secs();
        let mut data = Vec::with_capacity(TIMESTAMP_PREFIX_LEN + secret.len());
        data.extend_from_slice(&now.to_be_bytes());
        data.extend_from_slice(secret);
        self.js_set(STORE_MSG_SECRET, &key, &data).await?;

        // Self-index only when the host can't enumerate; an enumerate-capable
        // host derives the key set from the store directly (see all_keys).
        if self.needs_self_index() {
            let mut keys: Vec<String> = self
                .js_get_json(STORE_META, META_MSG_SECRET_KEYS)
                .await?
                .unwrap_or_default();
            if !keys.iter().any(|k| k == &key) {
                keys.push(key);
                self.js_set_json(STORE_META, META_MSG_SECRET_KEYS, &keys)
                    .await?;
            }
        }
        Ok(())
    }

    /// Batched variant. Builds the `[(key, value)]` batch once and writes it in
    /// a single `setMany` crossing (history sync delivers tens of thousands of
    /// secrets at once). The self-index is only maintained for non-enumerable
    /// hosts, and even then loaded/rewritten ONCE (HashSet dedupe → O(n), not
    /// the O(n²) a naive per-entry read+rewrite would cost).
    #[cfg_attr(
        feature = "memory-profiling",
        tracing::instrument(name = "bridge.store.msg_secrets", level = "trace", skip_all)
    )]
    async fn put_msg_secrets(&self, entries: Vec<MsgSecretEntry>) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }

        // Single timestamp for the batch; the BE prefix powers
        // delete_expired_msg_secrets (same format as put_msg_secret).
        let now_bytes = wacore::time::now_secs().to_be_bytes();
        let mut batch: Vec<(String, Vec<u8>)> = Vec::with_capacity(entries.len());
        for entry in entries {
            let key = compound_store_key([
                entry.chat.as_ref(),
                entry.sender.as_ref(),
                entry.msg_id.as_ref(),
            ]);
            let mut data = Vec::with_capacity(TIMESTAMP_PREFIX_LEN + entry.secret.len());
            data.extend_from_slice(&now_bytes);
            data.extend_from_slice(entry.secret.as_ref());
            batch.push((key, data));
        }
        let stored = batch.len();

        // Self-index (non-enumerable hosts only): extend the index BEFORE the
        // value writes. Ordering matters for crash safety: a dangling index
        // entry (key indexed, value write later failed) is self-correcting —
        // delete_expired's scan treats a missing value as "drop from index". An
        // ORPHANED value (written but never indexed) is NOT self-correcting and
        // would live forever. So index-first trades a harmless transient for an
        // unbounded leak. Load once, dedupe via HashSet, rewrite once (O(n)).
        if self.needs_self_index() {
            let mut keys: Vec<String> = self
                .js_get_json(STORE_META, META_MSG_SECRET_KEYS)
                .await?
                .unwrap_or_default();
            let original_len = keys.len();
            let mut seen: std::collections::HashSet<String> = keys.iter().cloned().collect();
            for (key, _) in &batch {
                if seen.insert(key.clone()) {
                    keys.push(key.clone());
                }
            }
            if keys.len() != original_len {
                self.js_set_json(STORE_META, META_MSG_SECRET_KEYS, &keys)
                    .await?;
            }
        }

        self.js_put_many(STORE_MSG_SECRET, pair_refs(&batch))
            .await?;
        Ok(stored)
    }

    async fn get_stored_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
    ) -> Result<Option<StoredMessageSecret>> {
        let key = compound_store_key([chat, sender, msg_id]);
        // The prefix is local retention time, not the parent's event time.
        // This format never persisted the latter, so report it as unknown.
        self.js_get(STORE_MSG_SECRET, &key)
            .await?
            .map(|data| {
                StoredMessageSecret::from_stored_bytes(
                    data.get(TIMESTAMP_PREFIX_LEN..).unwrap_or_default(),
                    0,
                )
            })
            .transpose()
    }

    async fn delete_expired_msg_secrets(&self, cutoff_timestamp: i64) -> Result<u32> {
        // Key set from enumeration (enumerate hosts) or the JSON index (legacy
        // hosts) — same code path either way, satisfying "legacy still expires
        // via self-index".
        let keys = self
            .all_keys(STORE_MSG_SECRET, META_MSG_SECRET_KEYS)
            .await?;
        let (victims, mut survivors) = self
            .scan_expired(STORE_MSG_SECRET, &keys, cutoff_timestamp)
            .await?;
        // Re-read victims right before deleting: a concurrent put may have
        // rewritten one with a fresh timestamp. `revived` keys are NOT deleted
        // and stay in the index.
        let (victims, revived) = self
            .confirm_expired(STORE_MSG_SECRET, victims, cutoff_timestamp)
            .await?;
        survivors.extend(revived);

        if !victims.is_empty() && !self.js_delete_many(STORE_MSG_SECRET, &victims).await? {
            for key in &victims {
                self.js_delete(STORE_MSG_SECRET, key).await?;
            }
        }

        // Rewrite the index to the survivors only on the self-index path, and
        // only if anything was actually removed (deleted or vanished).
        if self.needs_self_index() && survivors.len() != keys.len() {
            self.js_set_json(STORE_META, META_MSG_SECRET_KEYS, &survivors)
                .await?;
        }
        Ok(victims.len() as u32)
    }
}

// ---------------------------------------------------------------------------
// DeviceStore
// ---------------------------------------------------------------------------

/// Tags a device-record JSON failure with its store/key so it keeps the same
/// shape `js_get_json` produced for this record before the authority split.
fn device_json_err(source: serde_json::Error) -> wacore::store::error::StoreError {
    wacore::store::error::StoreError::Serialization(Box::new(JsonStoreError {
        op: "deserialize",
        store: STORE_DEVICE.to_string(),
        key: DEVICE_RECORD.to_string(),
        source,
    }))
}

#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
impl DeviceStore for JsBackend {
    async fn save(&self, device: &Device) -> Result<()> {
        // The record carries the inline `account` field, so it is written
        // first and stays authoritative even if the sidecar step below fails.
        self.js_set_json(STORE_DEVICE, DEVICE_RECORD, device)
            .await?;

        // Sidecar kept for bridge builds that take the account from this key
        // instead of the record. After a successful save those readers see a
        // current sidecar when paired and none when unpaired. A partial
        // failure surfaces here; until the save is retried those readers may
        // see a stale sidecar, and concurrent writers get last-writer-wins.
        if let Some(ref account) = device.account {
            self.js_set(STORE_DEVICE, DEVICE_ACCOUNT, &account.encode_to_vec())
                .await?;
        } else {
            // An explicit null retires the account; the stale sidecar must go
            // or a sidecar-only reader would resurrect it.
            self.js_delete(STORE_DEVICE, DEVICE_ACCOUNT).await?;
        }

        Ok(())
    }

    async fn load(&self) -> Result<Option<Device>> {
        let raw = self.js_get(STORE_DEVICE, DEVICE_RECORD).await?;
        let Some(bytes) = raw else { return Ok(None) };

        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(device_json_err)?;
        // Presence is read off the raw JSON: only a record without the key is
        // the missing-field compatibility shape. An explicit null is the
        // current format saying "no account" and never consults the sidecar.
        let is_current = value
            .as_object()
            .is_some_and(|obj| obj.contains_key("account"));
        // A present key must hold a Device: null, scalars and arrays fail
        // here rather than passing as an absent device.
        let mut dev: Device = serde_json::from_value(value).map_err(device_json_err)?;
        if is_current {
            return Ok(Some(dev));
        }

        // Compatibility overlay, in memory only. Load never writes: persisting
        // here could overwrite a newer record written across these awaits, so
        // convergence onto the current format happens on the save path, which
        // already writes the record before reconciling the sidecar.
        if let Some(legacy) = self.js_get(STORE_DEVICE, DEVICE_ACCOUNT).await? {
            let account =
                wacore::store::device::account_serde::from_bytes(&legacy).map_err(|e| {
                    wacore::store::error::StoreError::Serialization(Box::new(DeviceAccountError {
                        store: STORE_DEVICE,
                        key: DEVICE_ACCOUNT,
                        source: e,
                    }))
                })?;
            dev.account = Some(Arc::new(account));
        }
        Ok(Some(dev))
    }

    async fn exists(&self) -> Result<bool> {
        Ok(self.js_get(STORE_DEVICE, DEVICE_RECORD).await?.is_some())
    }

    async fn create(&self) -> Result<i32> {
        let id = self.next_device_id.fetch_add(1, Ordering::Relaxed);
        // Materialize a default Device if none exists (same behavior as InMemoryBackend)
        if !self.exists().await? {
            self.save(&Device::new()).await?;
        }
        Ok(id)
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Parse a JS `Array<[string, Uint8Array]>` (the shape returned by `getMany`)
/// into owned `(key, value)` pairs. STRICT: a malformed tuple FAILS the whole
/// batch rather than being silently dropped — a dropped entry would look like a
/// missing key to the caller, which on the expiry path can prune a live key
/// from the self-index while its value is still stored.
fn parse_entry_array(
    value: JsValue,
    context: &'static str,
    max_entries: usize,
) -> Result<Vec<(String, Vec<u8>)>> {
    let arr: js_sys::Array = value
        .dyn_into()
        .map_err(|_| js_err_to_store_err(context, JsValue::from_str("expected array")))?;
    let len = arr.length() as usize;
    if len > max_entries {
        return Err(js_err_to_store_err(
            context,
            JsValue::from_str("returned more rows than requested keys"),
        ));
    }
    let malformed =
        || js_err_to_store_err(context, JsValue::from_str("malformed [key, value] entry"));
    let mut out = Vec::with_capacity(len);
    for entry in arr.iter() {
        let tuple = entry.dyn_into::<js_sys::Array>().map_err(|_| malformed())?;
        let key = tuple.get(0).as_string().ok_or_else(malformed)?;
        let val = tuple
            .get(1)
            .dyn_into::<Uint8Array>()
            .map_err(|_| malformed())?;
        out.push((key, crate::js_bytes::to_vec(&val)));
    }
    Ok(out)
}

async fn resolve_promise(value: JsValue) -> std::result::Result<JsValue, JsValue> {
    if value.is_instance_of::<Promise>() {
        JsFuture::from(Promise::unchecked_from_js(value)).await
    } else {
        Ok(value)
    }
}

/// Errors raised by the JS-provided storage callbacks (`get`/`set`/`delete`).
/// Distinct from `serde_json` (de)serialization failures and from validation
/// errors so consumers can downcast off `StoreError::Database`'s source chain
/// to discriminate.
#[derive(Debug, thiserror::Error)]
#[error("JS {context}: {message}")]
pub(crate) struct JsCallbackError {
    pub context: &'static str,
    pub message: String,
}

/// Wraps a `serde_json` (de)serialization failure with the `<store>/<key>`
/// context. Source chain preserves the original `serde_json::Error` for
/// downcast.
#[derive(Debug, thiserror::Error)]
#[error("{op} {store}/{key}")]
pub(crate) struct JsonStoreError {
    pub op: &'static str,
    pub store: String,
    pub key: String,
    #[source]
    pub source: serde_json::Error,
}

/// Wraps a device-account sidecar decode failure with its `<store>/<key>`
/// context. Same role as `JsonStoreError`: the chain walk in
/// `BridgeError::from_error_chain` turns it into an actionable `Storage`
/// operation instead of the generic wrapper text.
#[derive(Debug, thiserror::Error)]
#[error("deserialize {store}/{key}")]
pub(crate) struct DeviceAccountError {
    pub store: &'static str,
    pub key: &'static str,
    #[source]
    pub source: whatsapp_rust::waproto::protobuf::DecodeError,
}

fn js_err_to_store_err(context: &'static str, e: JsValue) -> wacore::store::error::StoreError {
    // Rejected promises normally carry an Error object, not a JS string.
    // `JsValue::as_string()` therefore returns `None` for the useful case and
    // the old fallback reduced the callback failure to an opaque debug value.
    // Reading `.message` keeps the original host/codec reason in the Rust
    // source chain without retaining a stack or adding work to the success path.
    let message = e
        .as_string()
        .or_else(|| {
            js_sys::Reflect::get(&e, &JsValue::from_str("message"))
                .ok()
                .and_then(|value| value.as_string())
        })
        .unwrap_or_else(|| format!("{e:?}"));
    wacore::store::error::StoreError::Database(Box::new(JsCallbackError { context, message }))
}

#[cfg(test)]
mod js_callback_error_tests {
    use super::*;
    use std::error::Error as _;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[test]
    fn rejected_error_object_preserves_its_message_in_the_source_chain() {
        let callback_error = js_sys::Error::new("session projection failed");
        let store_error = js_err_to_store_err("setMany", callback_error.into());

        assert_eq!(
            store_error.source().map(ToString::to_string).as_deref(),
            Some("JS setMany: session projection failed")
        );
    }
}

#[cfg(test)]
mod batch_store_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    /// A backend whose `setMany` records `[store, entries]` on `globalThis`
    /// under `slot`, and whose per-key handles throw if the batch path is not
    /// the one taken.
    fn recording_backend(slot: &str) -> JsBackend {
        let refuse = js_sys::Function::new_no_args("throw new Error('per-key write')");
        JsBackend::new(JsBackendHandles {
            commit_patch_fn: None,
            commit_snapshot_fn: None,
            touch_tc_token_fn: None,
            store_received_tc_token_fn: None,
            get_fn: refuse.clone(),
            set_fn: refuse.clone(),
            delete_fn: refuse,
            set_many_fn: Some(js_sys::Function::new_with_args(
                "store, entries",
                &format!("globalThis[{slot:?}] = [store, entries];"),
            )),
            delete_many_fn: None,
            get_many_fn: None,
            list_keys_fn: None,
            delete_prefix_fn: None,
            cap_enumerate: false,
            cap_prefix_delete: false,
        })
    }

    fn read_backend(slot: &str, callback: &str) -> JsBackend {
        let mut handles = super::device_account_authority_tests::mem_handles(slot);
        handles.get_fn = js_sys::Function::new_no_args("throw new Error('per-key read')");
        handles.get_many_fn = Some(js_sys::Function::new_with_args("store, keys", callback));
        JsBackend::new(handles)
    }

    #[test]
    async fn read_batches_use_one_host_call_per_chunk_and_preserve_found_rows() {
        let slot = "__batchReads";
        let calls = js_sys::Array::new();
        js_sys::Reflect::set(&js_sys::global(), &"__batchReadCalls".into(), &calls).unwrap();
        let backend = read_backend(
            slot,
            r#"
                globalThis.__batchReadCalls.push([store, keys.length]);
                return Promise.resolve(keys.slice().reverse().flatMap(key => {
                    const value = globalThis.__batchReads.get(store + ':' + key);
                    return value === undefined ? [] : [[key, value]];
                }));
            "#,
        );
        backend.put_session("alice:7", b"valid").await.unwrap();
        backend.put_session("bob:2", b"").await.unwrap();
        let mut addresses: Vec<Arc<str>> = (0..SCAN_CHUNK - 3)
            .map(|i| Arc::from(format!("missing:{i}")))
            .collect();
        addresses.extend(["alice:7", "bob:2", "alice:7", "absent"].map(Arc::from));
        let sessions = backend.get_sessions_batch(&addresses).await.unwrap();
        let expected = [
            ("alice:7", &b"valid"[..]),
            ("bob:2", &b""[..]),
            ("alice:7", &b"valid"[..]),
        ];
        assert_eq!(
            sessions
                .iter()
                .map(|(key, bytes)| (key.as_ref(), bytes.as_ref()))
                .collect::<Vec<_>>(),
            expected
        );
        assert!(backend.get_sessions_batch(&[]).await.unwrap().is_empty());

        let record = DeviceListRecord {
            user: Arc::from("alice"),
            devices: Box::new([]),
            timestamp: 123,
            phash: None,
            raw_id: None,
        };
        backend.update_device_list(record).await.unwrap();
        let records = backend
            .get_devices_batch(&["missing", "alice"])
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].user.as_ref(), "alice");
        assert_eq!(records[0].timestamp, 123);

        let index_mac = [3; 32];
        let key = format!("regular:{}", to_hex(&index_mac));
        backend
            .js_set(STORE_MUTATION_MAC, &key, b"mac")
            .await
            .unwrap();
        let macs = backend
            .get_mutation_macs("regular", &[[9; 32], index_mac])
            .await
            .unwrap();
        assert_eq!(macs, HashMap::from([(index_mac, b"mac".to_vec())]));

        let seen = calls
            .iter()
            .map(|call| {
                let call = js_sys::Array::from(&call);
                (
                    call.get(0).as_string().unwrap(),
                    call.get(1).as_f64().unwrap() as usize,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            seen,
            [
                (STORE_SESSION.into(), SCAN_CHUNK - 1),
                (STORE_SESSION.into(), 1),
                (STORE_DEVICE_LIST.into(), 2),
                (STORE_MUTATION_MAC.into(), 2),
            ]
        );
    }

    #[test]
    async fn read_batches_work_without_get_many() {
        let backend = JsBackend::new(super::device_account_authority_tests::mem_handles(
            "__singleReads",
        ));
        backend.put_session("bob:2", b"old").await.unwrap();
        assert_eq!(
            backend
                .get_sessions_batch(&[Arc::from("absent"), Arc::from("bob:2")])
                .await
                .unwrap(),
            vec![(Arc::from("bob:2"), Bytes::from_static(b"old"))]
        );
        assert!(
            backend
                .get_devices_batch(&["absent"])
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            backend
                .get_mutation_macs("regular", &[[4; 32]])
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    async fn invalid_batch_responses_fail_without_single_read_fallback() {
        for (callback, expected) in [
            (
                "return [['unrequested', new Uint8Array(1)]];",
                "unrequested or duplicate",
            ),
            (
                "return [[keys[0], new Uint8Array(1)], [keys[0], new Uint8Array(1)]];",
                "unrequested or duplicate",
            ),
            ("return [[keys[0], 'malformed']];", "malformed"),
            (
                "return [[keys[0], new Uint8Array(1)], [keys[1], new Uint8Array(1)], [keys[0], new Uint8Array(1)]];",
                "more rows than requested keys",
            ),
            (
                "return Promise.reject(new Error('read failed'));",
                "read failed",
            ),
        ] {
            let backend = read_backend("__badBatch", callback);
            let error = backend
                .get_sessions_batch(&[Arc::from("alice:7"), Arc::from("bob:2")])
                .await
                .unwrap_err();
            assert!(
                std::error::Error::source(&error)
                    .unwrap()
                    .to_string()
                    .contains(expected)
            );
        }
    }

    fn recorded(slot: &str) -> (String, js_sys::Array) {
        let call = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str(slot))
            .expect("recorded call")
            .dyn_into::<js_sys::Array>()
            .expect("call is [store, entries]");
        let entries = call
            .get(1)
            .dyn_into::<js_sys::Array>()
            .expect("entries is an array");
        (call.get(0).as_string().expect("store name"), entries)
    }

    fn pair(entries: &js_sys::Array, index: u32) -> (String, Vec<u8>) {
        let tuple = entries
            .get(index)
            .dyn_into::<js_sys::Array>()
            .expect("entry is [key, value]");
        (
            tuple.get(0).as_string().expect("key"),
            crate::js_bytes::to_vec(&tuple.get(1).dyn_into::<Uint8Array>().expect("value")),
        )
    }

    /// The batch methods hand `setMany` the pairs the core already holds rather
    /// than a copy of them, so what crosses is what those slices carry: every
    /// key, every value, in the caller's order.
    #[test]
    async fn an_identity_batch_crosses_as_the_pairs_the_core_holds() {
        let backend = recording_backend("__identityBatch");
        let identities = [
            (Arc::from("5511999@s.whatsapp.net:0"), [7u8; 32]),
            (Arc::from("5511888@s.whatsapp.net:3"), [9u8; 32]),
        ];

        backend
            .put_identities_batch(&identities)
            .await
            .expect("batch write");

        let (store, entries) = recorded("__identityBatch");
        assert_eq!(store, STORE_IDENTITY);
        assert_eq!(entries.length(), 2);
        for (index, (address, key)) in identities.iter().enumerate() {
            let (crossed_key, crossed_value) = pair(&entries, index as u32);
            assert_eq!(crossed_key, address.as_ref());
            assert_eq!(crossed_value, key.as_slice());
        }
    }

    /// A pre-key id has no `&str` form, so its key is rendered per entry while
    /// the record crosses borrowed. Both halves have to land intact.
    #[test]
    async fn a_prekey_batch_renders_its_ids_and_keeps_its_records() {
        let backend = recording_backend("__prekeyBatch");
        let records = [
            (11u32, Bytes::from_static(b"first record")),
            (12u32, Bytes::from_static(b"second record")),
        ];

        // `store_prekeys_batch` also writes the max id through `js_set`, which
        // this backend refuses, so only the batch crossing is asserted.
        let _ = backend.store_prekeys_batch(&records, false).await;

        let (store, entries) = recorded("__prekeyBatch");
        assert_eq!(store, STORE_PREKEY);
        assert_eq!(entries.length(), 2);
        for (index, (id, record)) in records.iter().enumerate() {
            let (crossed_key, crossed_value) = pair(&entries, index as u32);
            assert_eq!(crossed_key, id.to_string());
            assert_eq!(crossed_value, record.as_ref());
        }
    }
}

/// Simple hex encoding for byte slices (avoids adding `hex` crate dependency).
fn to_hex(bytes: &[u8]) -> String {
    const HEX_CHARS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX_CHARS[(b >> 4) as usize] as char);
        s.push(HEX_CHARS[(b & 0xf) as usize] as char);
    }
    s
}

#[cfg(test)]
mod device_account_authority_tests {
    use super::*;
    use std::sync::Arc;
    use wacore::store::device::account_serde;
    use wasm_bindgen_test::wasm_bindgen_test as test;
    use whatsapp_rust::waproto;

    type StoreError = wacore::store::error::StoreError;

    pub(super) fn mem_handles(slot: &str) -> JsBackendHandles {
        js_sys::Reflect::set(
            &js_sys::global(),
            &JsValue::from_str(slot),
            &js_sys::Map::new().into(),
        )
        .expect("slot init");
        JsBackendHandles {
            commit_patch_fn: None,
            commit_snapshot_fn: None,
            touch_tc_token_fn: None,
            store_received_tc_token_fn: None,
            get_fn: js_sys::Function::new_with_args(
                "store, key",
                &format!(
                    "const v = globalThis[{slot:?}].get(store + ':' + key); \
                     return (v === undefined) ? null : v;"
                ),
            ),
            set_fn: js_sys::Function::new_with_args(
                "store, key, value",
                &format!("globalThis[{slot:?}].set(store + ':' + key, value);"),
            ),
            delete_fn: js_sys::Function::new_with_args(
                "store, key",
                &format!("globalThis[{slot:?}].delete(store + ':' + key);"),
            ),
            set_many_fn: None,
            delete_many_fn: None,
            get_many_fn: None,
            list_keys_fn: None,
            delete_prefix_fn: None,
            cap_enumerate: false,
            cap_prefix_delete: false,
        }
    }

    fn mem_backend(slot: &str) -> JsBackend {
        JsBackend::new(mem_handles(slot))
    }

    fn failing_fn(message: &str) -> js_sys::Function {
        js_sys::Function::new_no_args(&format!("throw new Error({message:?})"))
    }

    fn fixture_account() -> Arc<waproto::whatsapp::ADVSignedDeviceIdentity> {
        Arc::new({
            let mut __fixture = waproto::whatsapp::ADVSignedDeviceIdentity::default();
            __fixture.details = Some(b"fictitious-details".to_vec());
            __fixture.account_signature_key = Some(vec![7; 32]);
            __fixture.account_signature = Some(vec![8; 64]);
            __fixture.device_signature = Some(vec![9; 64]);
            __fixture
        })
    }

    fn same_account(
        a: &waproto::whatsapp::ADVSignedDeviceIdentity,
        b: &waproto::whatsapp::ADVSignedDeviceIdentity,
    ) -> bool {
        account_serde::to_bytes(a) == account_serde::to_bytes(b)
    }

    // Core revisions before the inline field (whatsapp-rust #414 changed
    // `#[serde(skip, default)] account` to `#[serde(with = "account_serde")]`)
    // serialized records without the `account` key. Stripping it reproduces
    // that missing-field compatibility shape against the pinned core.
    async fn seed_legacy_device_json(backend: &JsBackend, device: &Device) {
        let mut value = serde_json::to_value(device).expect("device serializes");
        let removed = value
            .as_object_mut()
            .expect("device is an object")
            .remove("account");
        assert!(removed.is_some(), "new-format JSON must carry the key");
        backend
            .js_set(
                STORE_DEVICE,
                DEVICE_RECORD,
                &serde_json::to_vec(&value).expect("json bytes"),
            )
            .await
            .expect("seed record");
    }

    async fn seed_legacy_account(backend: &JsBackend, bytes: &[u8]) {
        backend
            .js_set(STORE_DEVICE, DEVICE_ACCOUNT, bytes)
            .await
            .expect("seed account");
    }

    async fn legacy_account(backend: &JsBackend) -> Option<Vec<u8>> {
        backend
            .js_get(STORE_DEVICE, DEVICE_ACCOUNT)
            .await
            .expect("read legacy key")
    }

    async fn record_has_account_field(backend: &JsBackend) -> bool {
        let raw = backend
            .js_get(STORE_DEVICE, DEVICE_RECORD)
            .await
            .expect("read record")
            .expect("record present");
        serde_json::from_slice::<serde_json::Value>(&raw)
            .expect("valid json")
            .as_object()
            .expect("record is an object")
            .contains_key("account")
    }

    #[test]
    async fn current_record_with_account_roundtrips() {
        let backend = mem_backend("dev-acct-roundtrip");
        let mut device = Device::new();
        device.account = Some(fixture_account());

        backend.save(&device).await.expect("save");
        let loaded = backend.load().await.expect("load").expect("device present");
        let account = loaded.account.expect("account present");
        assert!(same_account(&account, &fixture_account()));
    }

    #[test]
    async fn explicit_null_is_not_resurrected_by_stale_legacy_key() {
        let backend = mem_backend("dev-acct-stale-null");
        let device = Device::new();
        assert!(device.account.is_none());
        backend.save(&device).await.expect("save");
        seed_legacy_account(&backend, &account_serde::to_bytes(&fixture_account())).await;

        let loaded = backend.load().await.expect("load").expect("device present");
        assert!(
            loaded.account.is_none(),
            "current record says null; legacy key must not override it"
        );
    }

    #[test]
    async fn save_without_account_clears_stale_legacy_key() {
        let backend = mem_backend("dev-acct-save-clears");
        let mut paired = Device::new();
        paired.account = Some(fixture_account());
        backend.save(&paired).await.expect("save paired");

        let unpaired = Device::new();
        backend.save(&unpaired).await.expect("save unpaired");

        assert!(legacy_account(&backend).await.is_none());
        let loaded = backend.load().await.expect("load").expect("device present");
        assert!(loaded.account.is_none());
    }

    #[test]
    async fn legacy_record_without_field_overlays_legacy_key_without_writing() {
        let backend = mem_backend("dev-acct-legacy-overlay");
        let mut device = Device::new();
        device.account = Some(fixture_account());
        seed_legacy_device_json(&backend, &device).await;
        seed_legacy_account(&backend, &account_serde::to_bytes(&fixture_account())).await;

        let loaded = backend.load().await.expect("load").expect("device present");
        let account = loaded.account.expect("overlaid account");
        assert!(same_account(&account, &fixture_account()));
        // The read persisted nothing: the sidecar stays until a save carries
        // the overlay onto the current format.
        assert!(legacy_account(&backend).await.is_some());
        assert!(!record_has_account_field(&backend).await);
    }

    #[test]
    async fn save_converges_legacy_state_onto_current_format() {
        let backend = mem_backend("dev-acct-legacy-converge");
        let mut device = Device::new();
        device.account = Some(fixture_account());
        seed_legacy_device_json(&backend, &device).await;
        seed_legacy_account(&backend, &account_serde::to_bytes(&fixture_account())).await;

        let loaded = backend.load().await.expect("load").expect("device present");
        backend.save(&loaded).await.expect("save converges");
        assert!(record_has_account_field(&backend).await);

        // The converged record answers on its own: removing the sidecar
        // changes nothing for current readers.
        backend
            .js_delete(STORE_DEVICE, DEVICE_ACCOUNT)
            .await
            .expect("drop sidecar");
        let reloaded = backend.load().await.expect("load").expect("device present");
        let account = reloaded.account.expect("record authority");
        assert!(same_account(&account, &fixture_account()));
    }

    #[test]
    async fn legacy_load_needs_no_writes() {
        let mut backend = mem_backend("dev-acct-legacy-readonly");
        let mut device = Device::new();
        device.account = Some(fixture_account());
        seed_legacy_device_json(&backend, &device).await;
        seed_legacy_account(&backend, &account_serde::to_bytes(&fixture_account())).await;
        backend.set_fn = failing_fn("write during load");
        backend.delete_fn = failing_fn("delete during load");

        let loaded = backend.load().await.expect("load").expect("device present");
        assert!(loaded.account.is_some());
    }

    #[test]
    async fn legacy_record_without_any_key_loads_without_account() {
        let backend = mem_backend("dev-acct-legacy-nokey");
        seed_legacy_device_json(&backend, &Device::new()).await;

        let loaded = backend.load().await.expect("load").expect("device present");
        assert!(loaded.account.is_none());
    }

    #[test]
    async fn stored_message_secret_validates_bytes_without_inventing_parent_time() {
        let backend = mem_backend("msg-secret-projection");
        assert!(
            backend
                .get_stored_msg_secret("chat", "sender", "id")
                .await
                .unwrap()
                .is_none()
        );
        backend
            .put_msg_secret("chat", "sender", "id", &[9; 32])
            .await
            .unwrap();
        let stored = backend
            .get_stored_msg_secret("chat", "sender", "id")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.secret.as_bytes(), &[9; 32]);
        assert_eq!(stored.message_ts, None);
        assert_eq!(
            backend
                .get_msg_secret("chat", "sender", "id")
                .await
                .unwrap(),
            Some(vec![9; 32])
        );

        let key = compound_store_key(["chat", "sender", "id"]);
        for length in [0, 7, 8, 39, 41] {
            backend
                .js_set(STORE_MSG_SECRET, &key, &vec![0; length])
                .await
                .unwrap();
            assert!(matches!(
                backend.get_stored_msg_secret("chat", "sender", "id").await,
                Err(StoreError::InvalidMessageSecret(_))
            ));
            assert!(matches!(
                backend.get_msg_secret("chat", "sender", "id").await,
                Err(StoreError::InvalidMessageSecret(_))
            ));
        }
    }

    #[test]
    async fn no_records_load_none() {
        let backend = mem_backend("dev-acct-absent");
        assert!(backend.load().await.expect("load").is_none());
    }

    #[test]
    async fn corrupt_legacy_account_is_an_error_not_silent_empty() {
        let backend = mem_backend("dev-acct-legacy-corrupt");
        seed_legacy_device_json(&backend, &Device::new()).await;
        seed_legacy_account(&backend, b"not-protobuf").await;

        let err = match backend.load().await {
            Err(e) => e,
            Ok(_) => panic!("corrupt legacy must fail"),
        };
        assert!(matches!(err, StoreError::Serialization(_)));
        let leaf = std::error::Error::source(&err).expect("typed source");
        assert!(
            leaf.downcast_ref::<DeviceAccountError>().is_some(),
            "sidecar context must survive in the chain"
        );
        assert!(legacy_account(&backend).await.is_some());
    }

    #[test]
    async fn corrupt_device_record_is_an_error() {
        let backend = mem_backend("dev-acct-record-corrupt");
        backend
            .js_set(STORE_DEVICE, DEVICE_RECORD, b"{broken")
            .await
            .expect("seed");
        seed_legacy_account(&backend, &account_serde::to_bytes(&fixture_account())).await;

        let err = match backend.load().await {
            Err(e) => e,
            Ok(_) => panic!("corrupt record must fail"),
        };
        assert!(matches!(err, StoreError::Serialization(_)));
    }

    #[test]
    async fn read_failure_propagates_as_storage_error() {
        let mut handles = mem_handles("dev-acct-read-fail");
        handles.get_fn = failing_fn("boom-get");
        let backend = JsBackend::new(handles);

        let err = match backend.load().await {
            Err(e) => e,
            Ok(_) => panic!("read failure must fail"),
        };
        assert!(matches!(err, StoreError::Database(_)));
    }

    #[test]
    async fn failed_new_record_write_preserves_last_usable_copy() {
        let backend = mem_backend("dev-acct-write-fail");
        let mut device = Device::new();
        device.account = Some(fixture_account());
        seed_legacy_device_json(&backend, &device).await;
        let legacy = account_serde::to_bytes(&fixture_account());
        seed_legacy_account(&backend, &legacy).await;

        let mut failing = mem_handles("dev-acct-write-fail-unused");
        failing.set_fn = failing_fn("boom-set");
        let failing = JsBackend::new(failing);
        // Point the failing backend at the same host map.
        js_sys::Reflect::set(
            &js_sys::global(),
            &JsValue::from_str("dev-acct-write-fail-unused"),
            &js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("dev-acct-write-fail"))
                .expect("shared map"),
        )
        .expect("share map");

        let err = failing
            .save(&Device::new())
            .await
            .expect_err("set failure must fail");
        assert!(matches!(err, StoreError::Database(_)));
        assert_eq!(legacy_account(&backend).await, Some(legacy));
        assert!(!record_has_account_field(&backend).await);
    }

    #[test]
    async fn cleanup_failure_surfaces_yet_new_record_stands() {
        let mut backend = mem_backend("dev-acct-cleanup-fail");
        backend.delete_fn = failing_fn("boom-delete");
        backend
            .js_set(
                STORE_DEVICE,
                DEVICE_RECORD,
                &serde_json::to_vec(&Device::new()).expect("json"),
            )
            .await
            .expect("seed current-format null record");
        seed_legacy_account(&backend, &account_serde::to_bytes(&fixture_account())).await;

        let err = backend
            .save(&Device::new())
            .await
            .expect_err("cleanup failure must surface");
        assert!(matches!(err, StoreError::Database(_)));

        // The new record landed before the destructive step, so it already
        // answers authoritatively despite the stale key still sitting there.
        let loaded = backend.load().await.expect("load").expect("device present");
        assert!(loaded.account.is_none());

        backend.delete_fn = js_sys::Function::new_with_args(
            "store, key",
            &format!(
                "globalThis[{:?}].delete(store + ':' + key);",
                "dev-acct-cleanup-fail"
            ),
        );
        backend.save(&Device::new()).await.expect("retry save");
        assert!(legacy_account(&backend).await.is_none());
    }

    #[test]
    async fn stored_null_scalar_and_array_are_malformed_records() {
        for (slot, raw) in [
            ("dev-acct-null", b"null".as_slice()),
            ("dev-acct-num", b"5".as_slice()),
            ("dev-acct-str", b"\"device\"".as_slice()),
            ("dev-acct-arr", b"[]".as_slice()),
        ] {
            let backend = mem_backend(slot);
            backend
                .js_set(STORE_DEVICE, DEVICE_RECORD, raw)
                .await
                .expect("seed");
            match backend.load().await {
                Err(e) => assert!(matches!(e, StoreError::Serialization(_))),
                Ok(_) => panic!("{slot} must fail"),
            }
        }
    }

    #[test]
    async fn malformed_object_is_an_error_not_an_empty_device() {
        let backend = mem_backend("dev-acct-bad-object");
        backend
            .js_set(
                STORE_DEVICE,
                DEVICE_RECORD,
                b"{\"account\":null,\"registration_id\":\"not-a-number\"}",
            )
            .await
            .expect("seed");
        match backend.load().await {
            Err(e) => assert!(matches!(e, StoreError::Serialization(_))),
            Ok(_) => panic!("malformed object must fail"),
        }
    }

    #[test]
    async fn inline_account_present_absent_and_null_through_real_serde() {
        let mut paired = Device::new();
        paired.account = Some(fixture_account());
        let json = serde_json::to_string(&paired).expect("serialize");
        assert!(json.contains("\"account\""));
        let restored: Device = serde_json::from_str(&json).expect("deserialize");
        assert!(same_account(
            &restored.account.expect("present account"),
            &fixture_account()
        ));

        let unpaired = Device::new();
        let json = serde_json::to_string(&unpaired).expect("serialize");
        assert!(json.contains("\"account\":null"));
        let restored: Device = serde_json::from_str(&json).expect("deserialize");
        assert!(restored.account.is_none());

        let mut value = serde_json::to_value(&unpaired).expect("to value");
        value.as_object_mut().expect("object").remove("account");
        let restored: Device = serde_json::from_value(value).expect("missing field defaults");
        assert!(restored.account.is_none());
    }

    #[test]
    async fn save_with_account_keeps_sidecar_decodable_for_sidecar_readers() {
        let backend = mem_backend("dev-acct-dual-write");
        let mut device = Device::new();
        device.account = Some(fixture_account());
        backend.save(&device).await.expect("save");

        let raw = legacy_account(&backend).await.expect("legacy key present");
        let decoded = account_serde::from_bytes(&raw).expect("old readers decode the legacy key");
        assert!(same_account(&decoded, &fixture_account()));
        assert!(record_has_account_field(&backend).await);
    }
}

#[cfg(test)]
mod generated_callback_tests {
    use super::*;
    use std::error::Error as _;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn object(source: &str) -> JsValue {
        let value = js_sys::eval(source).expect("storage callback fixture");
        for name in [
            "commitPatch",
            "commitSnapshot",
            "touchTcTokenSenderTimestamp",
            "storeReceivedTcToken",
        ] {
            if !js_sys::Reflect::has(&value, &name.into()).unwrap() {
                let reject = js_sys::Function::new_no_args(
                    "throw new Error('atomic operation not exercised by this fixture')",
                );
                js_sys::Reflect::set(&value, &name.into(), &reject).unwrap();
            }
        }
        value
    }

    #[test]
    fn registration_preserves_getter_order_and_ignores_declaration_only_callbacks() {
        let value = object(
            r#"(() => {
            const reads = [];
            const store = { reads };
            for (const name of ['get','set','delete','commitPatch','commitSnapshot','touchTcTokenSenderTimestamp','storeReceivedTcToken','setMany','deleteMany','getMany','listKeys','deletePrefix']) {
                Object.defineProperty(store, name, { get() { reads.push(name); return () => null; } });
            }
            Object.defineProperty(store, 'capabilities', { get() { reads.push('capabilities'); return {}; } });
            for (const name of ['listEntries', 'flush']) {
                Object.defineProperty(store, name, { get() { throw new Error('declaration only: ' + name); } });
            }
            return store;
        })()"#,
        );
        let handles = JsBackendHandles::from_js(&value).expect("valid required callbacks");
        assert!(handles.set_many_fn.is_none());
        assert!(handles.delete_many_fn.is_none());
        assert!(handles.get_many_fn.is_none());
        let reads = js_sys::Reflect::get(&value, &"reads".into()).unwrap();
        let reads: Vec<String> = js_sys::Array::from(&reads)
            .iter()
            .map(|v| v.as_string().unwrap())
            .collect();
        assert_eq!(
            reads,
            [
                "get",
                "set",
                "delete",
                "commitPatch",
                "commitSnapshot",
                "touchTcTokenSenderTimestamp",
                "storeReceivedTcToken",
                "setMany",
                "deleteMany",
                "getMany",
                "listKeys",
                "deletePrefix",
                "capabilities",
                "capabilities",
                "capabilities"
            ]
        );
    }

    #[test]
    fn optional_storage_getters_remain_tolerant_and_capabilities_require_handles() {
        let value = object(
            r#"({
            get() {}, set() {}, delete() {},
            get setMany() { throw new Error('optional'); },
            deleteMany: 42, getMany() {},
            get listKeys() { throw new Error('optional'); },
            deletePrefix() {}, capabilities: { batch: true, enumerate: true, prefixDelete: true }
        })"#,
        );
        let handles = JsBackendHandles::from_js(&value).unwrap();
        assert!(handles.set_many_fn.is_none());
        assert!(handles.delete_many_fn.is_none());
        assert!(handles.get_many_fn.is_some());
        let backend = JsBackend::new(handles);
        assert!(!backend.has_enumerate);
        assert!(backend.has_prefix_delete);
        let error = JsBackendHandles::from_js(&object("({get: 42})"))
            .err()
            .expect("invalid required callback");
        assert!(
            matches!(error, crate::errors::BridgeError::InvalidArgument {field, reason} if field == "store" && reason == "store.get must be a function")
        );
    }

    #[test]
    async fn generated_handles_preserve_null_receiver_and_storage_errors() {
        let value = object(
            r#"({
            get: function() { 'use strict'; if (this !== null) throw new Error('receiver'); return null; },
            set: function() { 'use strict'; if (this !== null) throw new Error('receiver'); throw new Error('sync store failure'); },
            delete: function() { 'use strict'; if (this !== null) throw new Error('receiver'); return Promise.reject(new Error('async store failure')); }
        })"#,
        );
        let backend = JsBackend::new(JsBackendHandles::from_js(&value).unwrap());
        assert!(backend.js_get("session", "test").await.unwrap().is_none());
        let error = backend
            .js_set("session", "test", b"value")
            .await
            .unwrap_err();
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("sync store failure")
        );
        let error = backend.js_delete("session", "test").await.unwrap_err();
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("async store failure")
        );
    }
    #[test]
    async fn generated_crud_preserves_keys_bytes_json_and_absence() {
        let value = object(
            r#"(() => {
            const records=new Map(),calls=[];
            return {records,calls,
                get(store,key){calls.push(['get',store,key]);return records.get(store+':'+key)??null;},
                set(store,key,value){calls.push(['set',store,key]);records.set(store+':'+key,value);},
                delete(store,key){calls.push(['delete',store,key]);records.delete(store+':'+key);}
            };
        })()"#,
        );
        let backend = JsBackend::new(JsBackendHandles::from_js(&value).unwrap());
        assert!(backend.get_session("absent").await.unwrap().is_none());
        backend
            .put_session("alice:7", &[0, 128, 255])
            .await
            .unwrap();
        assert_eq!(
            backend
                .get_session("alice:7")
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &[0, 128, 255]
        );
        backend.store_prekey(u32::MAX, &[9], false).await.unwrap();
        assert_eq!(
            backend
                .load_prekey(u32::MAX)
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &[9]
        );
        assert!(backend.get_sync_key(&[0, 15, 255]).await.unwrap().is_none());
        assert!(backend.get_lid_mapping("user:lid").await.unwrap().is_none());
        assert!(
            !backend
                .has_same_base_key("alice:7", "id:1", &[4])
                .await
                .unwrap()
        );
        backend
            .save_base_key("alice:7", "id:1", &[4])
            .await
            .unwrap();
        assert!(
            backend
                .has_same_base_key("alice:7", "id:1", &[4])
                .await
                .unwrap()
        );
        assert!(
            !backend
                .has_same_base_key("alice:7", "id:1", &[5])
                .await
                .unwrap()
        );
        backend.delete_base_key("alice:7", "id:1").await.unwrap();
        assert!(
            !backend
                .has_same_base_key("alice:7", "id:1", &[4])
                .await
                .unwrap()
        );
        assert!(backend.get_version("regular").await.unwrap().is_none());
        backend
            .set_version("regular", HashState::default())
            .await
            .unwrap();
        assert_eq!(
            backend
                .get_version("regular")
                .await
                .unwrap()
                .unwrap()
                .version,
            0
        );
        let record = DeviceListRecord {
            user: Arc::from("user:7"),
            devices: vec![].into_boxed_slice(),
            timestamp: 42,
            phash: None,
            raw_id: None,
        };
        let expected = serde_json::to_vec(&record).unwrap();
        backend.update_device_list(record).await.unwrap();
        assert_eq!(
            backend
                .js_get("device_list", "user:7")
                .await
                .unwrap()
                .unwrap(),
            expected
        );
        let calls: Vec<Vec<String>> =
            serde_wasm_bindgen::from_value(js_sys::Reflect::get(&value, &"calls".into()).unwrap())
                .unwrap();
        for (operation, store, key) in [
            ("set", "session", "alice:7"),
            ("set", "prekey", "4294967295"),
            ("get", "sync_key", "000fff"),
            ("get", "lid_mapping", "lid:user:lid"),
            ("set", "base_key", "alice:7:id:1"),
            ("set", "device_list", "user:7"),
        ] {
            assert!(
                calls.contains(&vec![operation.into(), store.into(), key.into()]),
                "missing {operation} {store} {key}"
            );
        }
    }

    #[test]
    async fn generated_batches_preserve_native_pairs_and_fallback_fail_fast() {
        let value = object(
            r#"(() => {
            const writes=[];return {writes,get(){return null;},delete(){},
            set(store,key,bytes){writes.push([store,key,Array.from(bytes)]);if(key==='second')throw new Error('stop second');}};
        })()"#,
        );
        let backend = JsBackend::new(JsBackendHandles::from_js(&value).unwrap());
        let pairs: Vec<(Arc<str>, Bytes)> = vec![
            (Arc::from("first"), Bytes::from_static(&[0, 255])),
            (Arc::from("second"), Bytes::from_static(&[128])),
            (Arc::from("third"), Bytes::from_static(&[1])),
        ];
        let error = backend.put_sessions_batch(&pairs).await.unwrap_err();
        assert!(error.source().unwrap().to_string().contains("stop second"));
        let writes = js_sys::Array::from(&js_sys::Reflect::get(&value, &"writes".into()).unwrap());
        assert_eq!(writes.length(), 2);
        let value = object(
            r#"(() => {const writes=[];return {writes,get(){return null;},set(){throw new Error('not batched');},delete(){},capabilities:{batch:true},setMany(store,pairs){writes.push([store,pairs.map(([key,bytes])=>[key,Array.from(bytes)])]);}};})()"#,
        );
        let backend = JsBackend::new(JsBackendHandles::from_js(&value).unwrap());
        backend.put_sessions_batch(&pairs).await.unwrap();
        let writes: serde_json::Value =
            serde_wasm_bindgen::from_value(js_sys::Reflect::get(&value, &"writes".into()).unwrap())
                .unwrap();
        assert_eq!(
            writes,
            serde_json::json!([[
                "session",
                [["first", [0, 255]], ["second", [128]], ["third", [1]]]
            ]])
        );
    }
}

#[cfg(test)]
mod atomic_storage_contract_tests {
    use super::*;
    use std::error::Error as _;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn host(slot: &str) -> (JsValue, JsBackend) {
        let value = js_sys::Function::new_with_args(
            "slot",
            include_str!("../tests/fixtures/atomic-storage.js"),
        )
        .call1(&JsValue::NULL, &slot.into())
        .unwrap();
        let backend = JsBackend::new(JsBackendHandles::from_js(&value).unwrap());
        (value, backend)
    }
    fn failure(host: &JsValue, mode: &str) {
        js_sys::Reflect::get(host, &"setFailure".into())
            .unwrap()
            .dyn_into::<js_sys::Function>()
            .unwrap()
            .call1(&JsValue::NULL, &mode.into())
            .unwrap();
    }
    fn patch(version: u64) -> HashState {
        HashState {
            version,
            hash: [version as u8; 128],
            ..Default::default()
        }
    }
    fn mac(index: u8, value: u8) -> AppStateMutationMAC {
        AppStateMutationMAC {
            index_mac: vec![index; 32],
            value_mac: vec![value; 32],
        }
    }

    #[test]
    async fn missing_atomic_callbacks_never_fall_back_to_separate_crud_calls() {
        let backend = JsBackend::new(super::device_account_authority_tests::mem_handles(
            "atomic-missing",
        ));
        let error = backend
            .commit_patch("regular", patch(1), &[], &[mac(1, 1)])
            .await
            .unwrap_err();
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("host must provide atomic commitPatch")
        );
        let error = backend
            .commit_snapshot_with_labels("regular", patch(1), &[mac(1, 1)], None)
            .await
            .unwrap_err();
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("host must provide atomic commitSnapshot")
        );
        assert!(
            backend
                .touch_tc_token_sender_timestamp("jid", 1)
                .await
                .unwrap_err()
                .source()
                .unwrap()
                .to_string()
                .contains("host must provide atomic token merging")
        );
        assert!(
            backend
                .store_received_tc_token("jid", b"token", 1)
                .await
                .unwrap_err()
                .source()
                .unwrap()
                .to_string()
                .contains("host must provide atomic token merging")
        );
        assert!(backend.get_version("regular").await.unwrap().is_none());
        assert!(
            backend
                .get_mutation_mac("regular", &[1; 32])
                .await
                .unwrap()
                .is_none()
        );
        assert!(backend.get_tc_token("jid").await.unwrap().is_none());
    }

    // Mirrors the pinned core's wacore/tests/support/tc_token_contract.rs.
    #[test]
    async fn token_contract_preserves_both_buckets_across_shared_host_adapters() {
        let (_, first) = host("atomic-token-contract");
        let (_, second) = host("atomic-token-contract");
        let jid = "100001@lid";
        first
            .touch_tc_token_sender_timestamp(jid, 9000)
            .await
            .unwrap();
        second
            .store_received_tc_token(jid, b"first", 3000)
            .await
            .unwrap();
        let row = first.get_tc_token(jid).await.unwrap().unwrap();
        assert_eq!(row.token, b"first");
        assert_eq!(row.token_timestamp, 3000);
        assert_eq!(row.sender_timestamp, Some(9000));
        for round in 0..16 {
            let jid = format!("race-{round}@lid");
            let (received, sender, stale, old_sender) = futures::join!(
                first.store_received_tc_token(&jid, b"new", 6000),
                second.touch_tc_token_sender_timestamp(&jid, 9000),
                second.store_received_tc_token(&jid, b"old", 2000),
                first.touch_tc_token_sender_timestamp(&jid, 1000),
            );
            received.unwrap();
            sender.unwrap();
            stale.unwrap();
            old_sender.unwrap();
            let row = second.get_tc_token(&jid).await.unwrap().unwrap();
            assert_eq!(row.token, b"new");
            assert_eq!(row.token_timestamp, 6000);
            assert_eq!(row.sender_timestamp, Some(9000));
            second
                .store_received_tc_token(&jid, b"equal", 6000)
                .await
                .unwrap();
            assert_eq!(
                first.get_tc_token(&jid).await.unwrap().unwrap().token,
                b"equal"
            );
        }
        assert_eq!(first.get_all_tc_token_jids().await.unwrap().len(), 17);
    }

    #[test]
    async fn callback_timestamps_preserve_i64_precision_and_placeholder_semantics() {
        let (_, backend) = host("atomic-token-i64");
        backend
            .touch_tc_token_sender_timestamp("jid", i64::MAX)
            .await
            .unwrap();
        backend
            .store_received_tc_token("jid", b"first", i64::MIN)
            .await
            .unwrap();
        backend
            .touch_tc_token_sender_timestamp("jid", i64::MIN)
            .await
            .unwrap();
        let row = backend.get_tc_token("jid").await.unwrap().unwrap();
        assert_eq!(row.token_timestamp, i64::MIN);
        assert_eq!(row.sender_timestamp, Some(i64::MAX));
        assert_eq!(row.token, b"first");
    }

    #[test]
    async fn patch_commit_removes_before_additions_and_keeps_the_index_in_step() {
        let (_, backend) = host("atomic-patch-overlap");
        backend
            .commit_patch("regular", patch(1), &[], &[mac(1, 1), mac(2, 2)])
            .await
            .unwrap();
        backend
            .commit_patch(
                "regular",
                patch(2),
                &[vec![1; 32], vec![2; 32]],
                &[mac(1, 3)],
            )
            .await
            .unwrap();
        assert_eq!(
            backend
                .get_version("regular")
                .await
                .unwrap()
                .unwrap()
                .version,
            2
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[1; 32]).await.unwrap(),
            Some(vec![3; 32])
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[2; 32]).await.unwrap(),
            None
        );
        let index: Vec<String> = backend
            .js_get_json(STORE_META, MUTATION_MAC_INDEX)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(index, vec![format!("regular:{}", to_hex(&[1; 32]))]);
        backend
            .commit_patch("regular_low", patch(1), &[], &[mac(1, 4)])
            .await
            .unwrap();
        backend
            .commit_patch("regular", patch(3), &[], &[])
            .await
            .unwrap();
        assert_eq!(
            backend
                .get_version("regular")
                .await
                .unwrap()
                .unwrap()
                .version,
            3
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[1; 32]).await.unwrap(),
            Some(vec![3; 32])
        );
        assert_eq!(
            backend
                .get_version("regular_low")
                .await
                .unwrap()
                .unwrap()
                .version,
            1
        );
        assert_eq!(
            backend
                .get_mutation_mac("regular_low", &[1; 32])
                .await
                .unwrap(),
            Some(vec![4; 32])
        );
        backend.clear_mutation_macs("regular").await.unwrap();
        assert_eq!(
            backend.get_mutation_mac("regular", &[1; 32]).await.unwrap(),
            None
        );
    }

    #[test]
    async fn snapshot_replaces_only_its_collection_and_index() {
        let (_, backend) = host("atomic-snapshot-replace");
        backend
            .commit_patch("regular", patch(1), &[], &[mac(1, 1), mac(2, 2)])
            .await
            .unwrap();
        backend
            .commit_patch("regular_low", patch(1), &[], &[mac(1, 4)])
            .await
            .unwrap();

        for (version, replacement, expected) in
            [(2, vec![mac(1, 3)], Some(vec![3; 32])), (3, vec![], None)]
        {
            backend
                .commit_snapshot_with_labels("regular", patch(version), &replacement, None)
                .await
                .unwrap();
            let state = backend.get_version("regular").await.unwrap().unwrap();
            assert_eq!(state.version, version);
            assert_eq!(state.hash, [version as u8; 128]);
            assert_eq!(
                backend.get_mutation_mac("regular", &[1; 32]).await.unwrap(),
                expected
            );
            assert_eq!(
                backend.get_mutation_mac("regular", &[2; 32]).await.unwrap(),
                None
            );
            let mut index: Vec<String> = backend
                .js_get_json(STORE_META, MUTATION_MAC_INDEX)
                .await
                .unwrap()
                .unwrap();
            index.sort_unstable();
            let mut expected_index = vec![format!("regular_low:{}", to_hex(&[1; 32]))];
            if !replacement.is_empty() {
                expected_index.insert(0, format!("regular:{}", to_hex(&[1; 32])));
            }
            assert_eq!(index, expected_index);
        }
        assert_eq!(
            backend
                .get_version("regular_low")
                .await
                .unwrap()
                .unwrap()
                .version,
            1
        );
        assert_eq!(
            backend
                .get_mutation_mac("regular_low", &[1; 32])
                .await
                .unwrap(),
            Some(vec![4; 32])
        );
    }

    #[test]
    async fn snapshot_errors_keep_old_or_complete_new_state() {
        let (value, writer) = host("atomic-snapshot-errors");
        let (_, reader) = host("atomic-snapshot-errors");
        writer
            .commit_patch("regular", patch(1), &[], &[mac(1, 1)])
            .await
            .unwrap();

        for (mode, visible_version) in [("before", 1), ("after", 2)] {
            failure(&value, mode);
            let error = writer
                .commit_snapshot_with_labels("regular", patch(2), &[mac(2, 2)], None)
                .await
                .unwrap_err();
            assert!(
                error
                    .source()
                    .unwrap()
                    .to_string()
                    .contains(&format!("{mode} commit"))
            );
            let state = reader.get_version("regular").await.unwrap().unwrap();
            assert_eq!(state.version, u64::from(visible_version));
            assert_eq!(state.hash, [visible_version; 128]);
            for index in [1, 2] {
                assert_eq!(
                    reader
                        .get_mutation_mac("regular", &[index; 32])
                        .await
                        .unwrap(),
                    (index == visible_version).then(|| vec![index; 32])
                );
            }
            let keys: Vec<String> = reader
                .js_get_json(STORE_META, MUTATION_MAC_INDEX)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                keys,
                vec![format!("regular:{}", to_hex(&[visible_version; 32]))]
            );
        }
    }

    #[test]
    async fn patch_errors_preserve_old_or_complete_new_state_and_the_original_cause() {
        let (value, backend) = host("atomic-patch-errors");
        backend
            .commit_patch("regular", patch(1), &[], &[mac(1, 1)])
            .await
            .unwrap();
        failure(&value, "before");
        let error = backend
            .commit_patch("regular", patch(2), &[vec![1; 32]], &[mac(2, 2)])
            .await
            .unwrap_err();
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("before commit")
        );
        assert_eq!(
            backend
                .get_version("regular")
                .await
                .unwrap()
                .unwrap()
                .version,
            1
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[1; 32]).await.unwrap(),
            Some(vec![1; 32])
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[2; 32]).await.unwrap(),
            None
        );
        failure(&value, "after");
        let error = backend
            .commit_patch("regular", patch(2), &[vec![1; 32]], &[mac(2, 2)])
            .await
            .unwrap_err();
        assert!(error.source().unwrap().to_string().contains("after commit"));
        assert_eq!(
            backend
                .get_version("regular")
                .await
                .unwrap()
                .unwrap()
                .version,
            2
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[1; 32]).await.unwrap(),
            None
        );
        assert_eq!(
            backend.get_mutation_mac("regular", &[2; 32]).await.unwrap(),
            Some(vec![2; 32])
        );
    }

    #[test]
    async fn rejected_token_merge_keeps_previous_bytes_and_timestamps() {
        let (value, backend) = host("atomic-token-error");
        backend
            .store_received_tc_token("jid", b"old", 10)
            .await
            .unwrap();
        failure(&value, "before");
        assert!(
            backend
                .touch_tc_token_sender_timestamp("jid", 20)
                .await
                .is_err()
        );
        assert!(
            backend
                .store_received_tc_token("jid", b"new", 30)
                .await
                .is_err()
        );
        let row = backend.get_tc_token("jid").await.unwrap().unwrap();
        assert_eq!(row.token, b"old");
        assert_eq!(row.token_timestamp, 10);
        assert_eq!(row.sender_timestamp, None);
    }
}

#[cfg(test)]
mod signal_address_tests {
    use super::*;
    use std::error::Error as _;
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn host(slot: &str) -> JsValue {
        js_sys::eval(include_str!("../tests/fixtures/signal-address-storage.js"))
            .unwrap()
            .dyn_into::<js_sys::Function>()
            .unwrap()
            .call1(&JsValue::NULL, &slot.into())
            .unwrap()
    }
    fn backend(value: &JsValue) -> JsBackend {
        JsBackend::new(JsBackendHandles::from_js(value).unwrap())
    }
    async fn addresses(store: &dyn SignalStore, user: &str) -> Vec<String> {
        let mut result = store
            .get_signal_addresses_for_user(user)
            .await
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        result.sort();
        result
    }

    #[test]
    async fn durable_enumeration_unions_namespaces_and_sources_across_adapters() {
        let first = backend(&host("signal-union"));
        first
            .put_session("Alice:1@s.whatsapp.net", b"session")
            .await
            .unwrap();
        first
            .put_identities_batch(&[
                (Arc::from("Alice:2@lid"), [1; 32]),
                (Arc::from("Alice:1@s.whatsapp.net"), [2; 32]),
            ])
            .await
            .unwrap();
        first
            .set_sender_key_status(
                "group",
                &[
                    ("Alice:3@lid", false),
                    ("Alice:1@s.whatsapp.net", true),
                    ("Alicee:3@lid", true),
                ],
            )
            .await
            .unwrap();
        for other in [
            "Alicee:1@lid",
            "alice:1@lid",
            "Alice_1:1@lid",
            "Alice%:1@lid",
            "Alice",
        ] {
            first.put_session(other, b"other").await.unwrap();
        }
        let second = backend(&host("signal-union"));
        assert_eq!(
            addresses(&second, "Alice").await,
            ["Alice:1@s.whatsapp.net", "Alice:2@lid", "Alice:3@lid"]
        );
        assert_eq!(addresses(&second, "Alice_1").await, ["Alice_1:1@lid"]);
        assert_eq!(addresses(&second, "Alice%").await, ["Alice%:1@lid"]);
        assert_eq!(addresses(&second, "alice").await, ["alice:1@lid"]);
        let isolated = backend(&host("signal-other-account"));
        assert!(addresses(&isolated, "Alice").await.is_empty());
        second
            .delete_session("Alice:1@s.whatsapp.net")
            .await
            .unwrap();
        second
            .delete_identity("Alice:1@s.whatsapp.net")
            .await
            .unwrap();
        second.clear_sender_key_devices("group").await.unwrap();
        assert_eq!(addresses(&first, "Alice").await, ["Alice:2@lid"]);
    }

    #[test]
    async fn unavailable_or_failed_enumeration_never_returns_a_partial_set() {
        let value = host("signal-errors");
        let fail = js_sys::Function::new_with_args(
            "store",
            "if(store === 'identity') throw new Error('identity scan failed'); return ['a:1@lid'];",
        );
        js_sys::Reflect::set(&value, &"listKeys".into(), &fail).unwrap();
        let error = backend(&value)
            .get_signal_addresses_for_user("a")
            .await
            .unwrap_err();
        assert!(
            error
                .source()
                .unwrap()
                .to_string()
                .contains("identity scan failed")
        );
        js_sys::Reflect::set(&value, &"capabilities".into(), &JsValue::NULL).unwrap();
        assert!(
            matches!(backend(&value).get_signal_addresses_for_user("a").await.unwrap_err(), wacore::store::error::StoreError::Io(error) if error.kind() == std::io::ErrorKind::Unsupported)
        );
    }

    fn set_batch(value: &JsValue, enabled: bool) {
        let capabilities = js_sys::Reflect::get(value, &"capabilities".into()).unwrap();
        js_sys::Reflect::set(&capabilities, &"batch".into(), &enabled.into()).unwrap();
    }

    fn reads(value: &JsValue) -> js_sys::Array {
        js_sys::Reflect::get(value, &"reads".into())
            .unwrap()
            .dyn_into()
            .unwrap()
    }

    /// Prove 1,025 tracking rows use bounded batches and retain each exact-user address once.
    #[test]
    async fn sender_tracking_reads_are_bounded_and_deduplicated() {
        let value = host("signal-bounded");
        set_batch(&value, true);
        let store = backend(&value);
        for index in 0..(SCAN_CHUNK * 2 + 1) {
            store
                .js_set_json(
                    STORE_SENDER_KEY_DEVICES,
                    &format!("group-{index}"),
                    &vec![
                        ("a:2@lid", false),
                        ("a@s.whatsapp.net.1", true),
                        ("aa:1@lid", true),
                    ],
                )
                .await
                .unwrap();
        }
        assert_eq!(
            addresses(&store, "a").await,
            ["a:2@lid", "a@s.whatsapp.net.1"]
        );
        assert_eq!(reads(&value).length(), 3);
        let calls: Vec<(String, String, usize)> =
            serde_wasm_bindgen::from_value(reads(&value).into()).unwrap();
        assert_eq!(
            calls,
            vec![
                (
                    "getMany".into(),
                    STORE_SENDER_KEY_DEVICES.into(),
                    SCAN_CHUNK
                ),
                (
                    "getMany".into(),
                    STORE_SENDER_KEY_DEVICES.into(),
                    SCAN_CHUNK
                ),
                ("getMany".into(), STORE_SENDER_KEY_DEVICES.into(), 1),
            ]
        );
    }

    /// Prove non-batch hosts use per-key reads and tolerate rows removed after listing.
    #[test]
    async fn sender_tracking_falls_back_by_key_and_skips_missing_rows() {
        let value = host("signal-fallback");
        let store = backend(&value);
        store
            .js_set_json(STORE_SENDER_KEY_DEVICES, "group", &vec![("a@lid.1", true)])
            .await
            .unwrap();
        let list = js_sys::Function::new_with_args(
            "store",
            "return store === 'sender_key_devices' ? ['missing','group'] : [];",
        );
        js_sys::Reflect::set(&value, &"listKeys".into(), &list).unwrap();
        let store = backend(&value);
        assert_eq!(addresses(&store, "a").await, ["a@lid.1"]);
        let calls: Vec<(String, String, String)> =
            serde_wasm_bindgen::from_value(reads(&value).into()).unwrap();
        assert_eq!(
            calls,
            vec![
                (
                    "get".into(),
                    STORE_SENDER_KEY_DEVICES.into(),
                    "missing".into()
                ),
                (
                    "get".into(),
                    STORE_SENDER_KEY_DEVICES.into(),
                    "group".into()
                ),
            ]
        );
    }

    /// Prove invalid JSON and tuple shapes retain their store/key context with either host profile.
    #[test]
    async fn invalid_sender_rows_preserve_json_context_in_both_host_profiles() {
        for batching in [false, true] {
            let value = host(if batching {
                "signal-bad-batch"
            } else {
                "signal-bad-single"
            });
            set_batch(&value, batching);
            let store = backend(&value);
            for bytes in [b"not json".as_slice(), b"[[42,true]]".as_slice()] {
                store
                    .js_set(STORE_SENDER_KEY_DEVICES, "bad-group", bytes)
                    .await
                    .unwrap();
                let error = store.get_signal_addresses_for_user("a").await.unwrap_err();
                let wacore::store::error::StoreError::Serialization(source) = error else {
                    panic!("expected JSON error")
                };
                let text = source.to_string();
                assert!(text.contains("sender_key_devices"), "{text}");
                assert!(text.contains("bad-group"), "{text}");
            }
        }
    }

    #[test]
    async fn builtin_memory_backend_enumerates_identity_and_sender_tracking_without_sessions() {
        let store = new_in_memory_backend();
        store.put_identity("a@lid.2", [2; 32]).await.unwrap();
        store
            .set_sender_key_status("group", &[("a@s.whatsapp.net.3", false)])
            .await
            .unwrap();
        let mut result = store.get_signal_addresses_for_user("a").await.unwrap();
        result.sort();
        assert_eq!(
            result,
            vec![Arc::<str>::from("a@lid.2"), Arc::from("a@s.whatsapp.net.3")]
        );
    }

    #[test]
    async fn core_cache_collects_cached_and_durable_addresses_through_js_adapter() {
        use wacore::libsignal::protocol::{ProtocolAddress, SessionRecord};
        use wacore::store::signal_cache::SignalStoreCache;
        let durable = backend(&host("signal-cache-union"));
        durable.put_identity("a:2@lid", [2; 32]).await.unwrap();
        durable
            .set_sender_key_status("group", &[("a:3@lid", true)])
            .await
            .unwrap();
        let cache = SignalStoreCache::new();
        cache
            .put_session(
                &ProtocolAddress::new("a@s.whatsapp.net", 1.into()),
                SessionRecord::new_fresh(),
            )
            .await;
        let result = cache
            .signal_addresses_for_user("a", &durable)
            .await
            .unwrap();
        assert!(
            result
                .iter()
                .any(|address| address.as_ref() == "a@s.whatsapp.net.1")
        );
        assert!(result.iter().any(|address| address.as_ref() == "a:2@lid"));
        assert!(result.iter().any(|address| address.as_ref() == "a:3@lid"));
    }
}
