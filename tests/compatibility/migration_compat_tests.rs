#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_automation::{DesktopAutomationStore, RoutineManager};
use son_memory::{StructuredMemory, VectorStore};
use son_tools::DefensiveToolRegistry;
use std::path::Path;

#[test]
fn preserves_existing_databases_configs_and_skill_manifests() {
    let root = Path::new(r"C:\AI\SON");
    if !root.exists() {
        return;
    }

    // 1. Live SQLite compatibility & non-destructive row count check
    let db_path = root.join("memory/son_structured.db");
    if db_path.is_file() {
        let structured = StructuredMemory::open(&db_path).unwrap();
        let (prefs, facts, events, contacts) = structured.table_counts().unwrap();
        assert!(prefs >= 2);
        assert!(facts >= 4);
        assert!(events >= 61);
        assert!(contacts >= 4);
    }

    // 2. Read-only legacy ChromaDB readability verification
    let chroma_path = root.join("memory/chroma.sqlite3");
    if chroma_path.is_file() {
        let previews = VectorStore::read_chroma_documents_readonly(&chroma_path, 50).unwrap();
        assert!(!previews.is_empty());
    }

    // 3. Skill manifests load completely
    let reg = DefensiveToolRegistry::new();
    let count = reg.load_skill_manifests(&root.join("skills")).unwrap();
    assert!(count >= 7);

    // 4. Existing config/routines.json & data/automations.json deserialize seamlessly
    let routines = RoutineManager::load(root.join("config/routines.json"));
    assert!(routines.list().contains_key("morning"));

    let automations = DesktopAutomationStore::load(root.join("data/automations.json"));
    assert!(!automations.list().is_empty());
}
