#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_memory::MemoryManager;
use std::collections::HashMap;

#[test]
fn full_l1_l2_l3_memory_lifecycle_persists_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let vec_a = vec![0.9_f32, 0.1, 0.0, 0.0];
    let vec_b = vec![0.0_f32, 0.1, 0.9, 0.0];

    let stored_vec_id;
    {
        let mgr = MemoryManager::open(dir.path()).unwrap();
        mgr.working
            .add_turn("user", "Remember RTX 4060 limit", HashMap::new());
        mgr.working
            .add_turn("assistant", "Got it, Dad!", HashMap::new());

        stored_vec_id = mgr
            .remember_fact_with_embedding("RTX 4060 has 8GB VRAM", "hardware", &vec_a)
            .unwrap();
        mgr.remember_fact_with_embedding("Dad enjoys coffee at 8am", "habits", &vec_b)
            .unwrap();

        let filtered = mgr
            .vectors
            .query_filtered("facts", &vec_a, Some("hardware"), 5)
            .unwrap();
        assert_eq!(filtered.len(), 1);
        assert!(filtered[0].text.contains("8GB VRAM"));
    }

    // Simulated restart: re-open MemoryManager on same directory
    let mgr2 = MemoryManager::open(dir.path()).unwrap();
    assert_eq!(mgr2.working.len(), 2);
    let facts = mgr2.structured.get_facts(None, 20).unwrap();
    assert_eq!(facts.len(), 2);

    // Update semantic document
    let updated = mgr2
        .vectors
        .update_document(
            &stored_vec_id,
            "RTX 4060 has 8188 MB VRAM",
            &vec_a,
            "{\"category\":\"hardware\",\"updated\":true}",
        )
        .unwrap();
    assert!(updated);

    let hits = mgr2.vectors.query("facts", &vec_a, 2).unwrap();
    assert_eq!(hits[0].text, "RTX 4060 has 8188 MB VRAM");

    // Delete fact & verify L2 + L3 cleanup
    let target_id = facts.iter().find(|f| f.category == "habits").unwrap().id;
    assert!(mgr2.delete_fact_and_vector(target_id).unwrap());
    assert_eq!(mgr2.structured.get_facts(None, 20).unwrap().len(), 1);
    assert_eq!(mgr2.vectors.count(Some("facts")).unwrap(), 1);

    // Non-destructive read-only Chroma compatibility check on legacy C:\AI\SON\memory\chroma.sqlite3
    let live_chroma = std::path::Path::new(r"C:\AI\SON\memory\chroma.sqlite3");
    if live_chroma.is_file() {
        let previews =
            son_memory::VectorStore::read_chroma_documents_readonly(live_chroma, 5).unwrap();
        assert!(!previews.is_empty());
        let search_hits =
            son_memory::VectorStore::search_chroma_documents_readonly(live_chroma, "SON", 5)
                .unwrap();
        let _ = search_hits.len();
    }
}
