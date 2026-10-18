use parking_lot::RwLock;
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// An immutable block in the settlement cryptographic audit trail
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AuditRecord {
    pub index: u64,
    pub timestamp_ns: u64,
    pub prev_hash: String,
    pub action: String,
    pub details: String,
    pub current_hash: String,
}

/// Cryptographic SHA-256 Hash-Chain Audit Journal
#[derive(Debug, Clone)]
pub struct AuditJournal {
    chain: Arc<RwLock<Vec<AuditRecord>>>,
}

impl Default for AuditJournal {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditJournal {
    pub fn new() -> Self {
        let genesis = AuditRecord {
            index: 0,
            timestamp_ns: 0,
            prev_hash: "0000000000000000000000000000000000000000000000000000000000000000".to_string(),
            action: "GENESIS".to_string(),
            details: "Settlement Audit Trail Initialized".to_string(),
            current_hash: "0000000000000000000000000000000000000000000000000000000000000000".to_string(),
        };

        Self {
            chain: Arc::new(RwLock::new(vec![genesis])),
        }
    }

    /// Appends a new tamper-evident settlement record into the hash chain
    pub fn append(&self, action: &str, details: &str) -> AuditRecord {
        let mut chain = self.chain.write();
        let last = chain.last().unwrap();

        let index = last.index + 1;
        let prev_hash = last.current_hash.clone();
        let timestamp_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0) as u64;

        let mut hasher = Sha256::new();
        hasher.update(index.to_be_bytes());
        hasher.update(timestamp_ns.to_be_bytes());
        hasher.update(prev_hash.as_bytes());
        hasher.update(action.as_bytes());
        hasher.update(details.as_bytes());
        let current_hash = format!("{:x}", hasher.finalize());

        let record = AuditRecord {
            index,
            timestamp_ns,
            prev_hash,
            action: action.to_string(),
            details: details.to_string(),
            current_hash,
        };

        chain.push(record.clone());
        record
    }

    /// Cryptographically verifies the integrity of the audit trail
    pub fn verify_integrity(&self) -> bool {
        let chain = self.chain.read();
        if chain.is_empty() {
            return false;
        }

        for i in 1..chain.len() {
            let prev = &chain[i - 1];
            let curr = &chain[i];

            if curr.prev_hash != prev.current_hash {
                return false;
            }

            let mut hasher = Sha256::new();
            hasher.update(curr.index.to_be_bytes());
            hasher.update(curr.timestamp_ns.to_be_bytes());
            hasher.update(curr.prev_hash.as_bytes());
            hasher.update(curr.action.as_bytes());
            hasher.update(curr.details.as_bytes());
            let computed = format!("{:x}", hasher.finalize());

            if curr.current_hash != computed {
                return false;
            }
        }

        true
    }

    pub fn len(&self) -> usize {
        self.chain.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
