# SON V5.2 Application Navigation & Layout (`APPLICATION_NAVIGATION.md`)

**Milestone:** SON V5.2  
**Date:** 2026-12-08  

---

## 1. Three-Zone Adaptive Shell (`Views/MainWindow.xaml`)
1. **Collapsible Left Sidebar Rail (`236 px` expanded / `64 px` collapsed, `Ctrl+B`):**
   - **Top:** Brand badge (`SON` + active assistant name), live **Assistant Profile Selector**, and prominent **+ New conversation (`Ctrl+N`)** button.
   - **Main:** `Home`, `Chat`, `Voice`, `Memory`.
   - **Productivity:** `Workflows`, `Automation`, `Browser`, `Computer Use`.
   - **System:** `Models & Providers`, `Connectors`, `Skills`, `Activity & Audit`, `System Health`, `Security`.
   - **Bottom:** `Settings`, `Help & About` modal trigger, and active user/assistant identity card with quick theme switcher.
2. **Compact Application Top Bar (`54 px`):**
   - Active workspace title + Assistant status/privacy badge.
   - Centered global search pill (`Ctrl+K`).
   - Contextual active model pill (displayed on `Home`, `Chat`, `Providers`, `Models`), notifications bell with unread badge, Context Panel toggle (`Ctrl+J`), and native caption controls.
3. **Optional Right Context Panel (`296 px`):**
   - Collapsed by default so core workflows keep full reading space; opens on demand via `Ctrl+J` and auto-collapses gracefully when width drops below `1040 px`.
