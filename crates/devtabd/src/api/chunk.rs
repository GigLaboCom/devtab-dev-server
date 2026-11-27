//! Chunking of long answers (§4.3) is done by the supervisor — the relay only forwards and checks Chrome's 1 MiB
//! limit. The algorithm is shared with the contract: `devtab_companion_api::chunk`.

pub use devtab_companion_api::chunk::{Joined, Reassembler, split};
