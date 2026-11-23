# Plan de développement — Tender + Agent Harness (parallélisable multi-agents)

Ce document découpe la feuille de route de **Tender** en **vagues (DAG) et lots indépendants à fichiers disjoints**, pour permettre à plusieurs agents (ou worktrees) de travailler **en parallèle sans conflits de merge** tout en garantissant la cohérence des interfaces Rust.

---

## Architecture retenue

### Principes directeurs
1. **Mode Chat natif intact** : `src/api.rs` et `history/*.json` restent 100% autonomes et rapides sans aucune dépendance externe.
2. **Mode Agent optionnel via `opencode serve` (HTTP REST + SSE)** :
   - Expose **100% des fonctionnalités** (`/undo` avec rollback Git, `/fork`, questions interactives, permissions complètes, sous-agents, changement modèle/effort par tour, liste/chargement de sessions).
   - Réutilise la stack HTTP + SSE déjà présente dans Tender (`reqwest` + `tokio` + `serde_json`).
3. **Mini proxy HTTP local intégré dans Tender (`127.0.0.1:<port>`)** :
   - Intercalé entre OpenCode et `https://api.fortytwo.network/v1`.
   - Règle les contraintes documentées de FortyTwo (`reasoning_effort` top-level strict, `reasoning` vs `reasoning_content`, validation stricte par modèle).
   - Garde la clé API dans Tender (jamais écrite dans `opencode.json`).
   - Intercepte `usage` (`prompt_tokens`, `completion_tokens`, `cached_tokens`) pour garder `/cost` et `F2` exacts.
4. **Abstraction `HarnessClient` découplée** :
   - Le TUI consomme uniquement des événements génériques (`AgentEvent`), ce qui permet d'ajouter un adaptateur **ACP** (`goose acp`, etc.) plus tard sans toucher à l'UI ni au proxy.

```text
┌──────────────────────────────────────────────────────────────────────┐
│                         Tender (binaire Rust)                        │
│                                                                      │
│  ┌─────────────────────┐      ┌───────────────────────────────────┐  │
│  │   TUI Ratatui       │◄────►│  Backend Chat direct (src/api.rs) │──┼──► FortyTwo API
│  │  (app / ui / input) │      └───────────────────────────────────┘  │
│  │                     │                                             │
│  │                     │      ┌───────────────────────────────────┐  │
│  │                     │◄────►│  HarnessClient (opencode serve)   │  │
│  └─────────────────────┘      └──────────────┬────────────────────┘  │
│                                              │ HTTP REST + SSE       │
│  ┌───────────────────────────────────────────┼────────────────────┐  │
│  │  Mini Proxy HTTP local (127.0.0.1:<port>) │                    │  │
│  │  • Normalise reasoning / reasoning_effort │                    │  │
│  │  • Injecte Bearer FORTYTWO_API_KEY        │                    │  │
│  │  • Collecte usage + cached_tokens (F2)    │                    │  │
│  └────────────────▲──────────────────────────┼────────────────────┘  │
└───────────────────┼──────────────────────────┼───────────────────────┘
                    │ /v1/chat/completions     │
                    │                          ▼
                    │           ┌──────────────────────────┐
                    └───────────┤  opencode serve (enfant) │
                                │  • Tools, MCP, Git undo  │
                                │  • Config isolée Tender  │
                                │  • agents/compaction.md  │
                                └──────────────────────────┘
```

---

## Graphe de parallélisme (DAG des vagues)

```text
Vague 0 (1 agent — séquentiel, court)
  └─ Lot 0: Contrats gelés + Cargo.toml + découpage socle
       │
       ▼
Vague 1 (5 agents en PARALLÈLE — 0 fichier partagé)
  ├─ Lot 1A: Proxy HTTP FortyTwo           (src/proxy.rs)
  ├─ Lot 1B: Process & Config OpenCode     (src/harness/process.rs, config.rs)
  ├─ Lot 1C: Client REST + SSE OpenCode    (src/harness/opencode.rs)
  ├─ Lot 1D: Hors-harness files + api      (src/files.rs, src/api.rs)
  └─ Lot 1E: Widgets UI Agent isolés       (src/ui/agent.rs, src/ui/agent_overlays.rs)
       │
       ▼ (Gate: merge + 1 test d'intégration cross-lots)
Vague 2 (1 agent intégrateur — ou 2A puis 2B en séquence courte)
  ├─ Lot 2A: Câblage App / commandes / input  (src/app/*)
  └─ Lot 2B: Câblage UI principal / header    (src/ui.rs, src/ui/overlays.rs)
       │
       ▼ (MVP Agent fonctionnel !)
Vague 3 (5 agents en PARALLÈLE — compaction, CLI, polish, ACP)
  ├─ Lot 3A: Compaction avancée, /handoff, MCP (src/app/handoff.rs, src/harness/config.rs)
  ├─ Lot 3B: Export agent & Snapshots          (src/history.rs, src/snapshot.rs)
  ├─ Lot 3C: CLI --agent --once                (src/cli.rs, src/cli/*)
  ├─ Lot 3D: Adaptateur ACP optionnel (Goose)  (src/harness/acp.rs)
  └─ Lot 3E: Tests E2E, CI & README            (tests/*, .github/workflows/ci.yml, README.md)
```

### Invariants partagés *(règles non négociables entre agents)*
- **Ownership strict** : chaque agent ne modifie que les fichiers de son lot ; s'il bloque sur un contrat partagé, il le remonte au lieu de contourner.
- **Auth proxy (1A ↔ 1B)** : le jeton local passe **uniquement** dans `Authorization: Bearer <local_token>` (standard OpenAI SDK), jamais dans un header custom.
- **Sémantique `AgentEvent` (1C ↔ 1E ↔ 2A)** : `TextDelta` / `ReasoningDelta` = fragments incrémentaux à concaténer ; `ToolUpdated(ToolCallItem)` = **snapshot complet** de l'outil (remplacé par `id`, jamais concaténé).
- **Schéma `config.json` (1B ↔ 1D ↔ 2A)** : clés optionnelles figées : `opencode_path` (string), `permission_policy` (`"strict" | "ask" | "auto"`), `mcp` (objet), `model_overrides` (objet `model_id -> { context, input, cached, output }`).
- **Prompt caching (1A)** : ne jamais muter ni tronquer d'anciens messages du préfixe dans le proxy.
- **Validation locale** : chaque lot passe `cargo test` et `cargo clippy` seul avant merge.

---

## Vague 0 — Socle & Contrats gelés *(1 agent, bloquant)*

Objectif : poser les dépendances, déclarations de modules et contrats Rust partagés pour débloquer 5 agents en parallèle sans conflit sur `Cargo.toml`, `src/main.rs` ou les types communs.

**Fichiers possédés** : `Cargo.toml`, `src/main.rs`, `src/harness/mod.rs`, `src/harness/types.rs`, `src/ui.rs` *(déclarations `mod agent; mod agent_overlays;` + stubs vides)*, `src/app.rs` *(découpage minimal + `AgentState` + `FoldKey`)*.

- [ ] **Dépendances (`Cargo.toml`)**
  - Activer les features Tokio nécessaires : `net`, `io-util`, `process`.
  - Ajouter `ignore` si retenu pour le respect `.gitignore` dans le Lot 1D (pour que `Cargo.toml` / `Cargo.lock` ne soient plus touchés en Vague 1).
- [ ] **Déclarer tous les nouveaux modules avec stubs compilables (`src/main.rs`, `src/harness/mod.rs`, `src/ui.rs`)**
  - `src/main.rs` : `mod proxy;` et `mod harness;`.
  - `src/harness/mod.rs` : `pub mod types; pub mod config; pub mod process; pub mod opencode;` (stubs vides).
  - `src/ui.rs` : `mod agent; mod agent_overlays;` (stubs vides) pour que le Lot 1E compile en isolation sans toucher `src/ui.rs`.
- [ ] **Mini-spike `opencode serve` + fixtures partagées (`tests/fixtures/`)**
  - Capturer/vérifier les routes réelles et 3–4 payloads JSON/SSE d'`opencode serve` (session, message, event SSE, permission, question) pour que **1B** et **1C** codent sur la même réalité vérifiée.
- [ ] **Geler les contrats dans `src/harness/types.rs`, `src/proxy.rs` et `src/ui/agent*.rs`**
  - Types forts (pas de `Value` aux frontières) : `ProxyUsageEvent`, `ProxyConfig`, `ProxyHandle`, `AgentMode`, `PermissionPolicy`, `PermissionDecision`, `ToolCallStatus`, `ToolCallItem`, `PermissionRequest`, `QuestionRequest`, `AgentSessionSummary`, `AgentMessage`, `AgentEvent`, trait `HarnessClient`, et signatures publiques des fonctions de rendu `src/ui/agent.rs` / `src/ui/agent_overlays.rs`.
- [ ] **Préparer `src/app.rs` pour Vague 1 & 2**
  - Définir `pub struct AgentState` (mode actif Chat/Agent, `AgentMode`, `session_id`, file de `PermissionRequest`, `QuestionRequest` active, statut harness, jauge contexte, `logs`).
  - Généraliser `FoldKey` (`Code(usize, usize)`, `Reasoning(usize)`, `Tool(usize, usize)`, `Diff(usize, usize)`).
  - Extraire les helpers autonomes si utile (`src/app/clipboard.rs`) pour alléger `src/app.rs`.

**Critère de fin Vague 0** : `cargo test` vert, tous les stubs/contrats compilent, prêt pour fan-out Vague 1.

---

## Vague 1 — Développement cœur en parallèle *(5 agents simultanés, zéro fichier partagé)*

### Lot 1A — Mini Proxy HTTP local Tender → FortyTwo
**Fichiers exclusifs** : `src/proxy.rs`

- [ ] Serveur loopback sur `127.0.0.1:0` (port éphémère) via `tokio::net::TcpListener`.
- [ ] Validation stricte du jeton local par requête (rejet `401` si absent/invalide).
- [ ] Relai `GET /v1/models` et `POST /v1/chat/completions` (streaming SSE chunk par chunk + JSON non-streaming).
- [ ] Normalisation des requêtes pour FortyTwo :
  - Convertir tout objet imbriqué `reasoning: { effort: "..." }` en `reasoning_effort` top-level (évite les `400`).
  - Mapper `reasoning_content` → `reasoning` dans les messages assistant entrants (FortyTwo ignore `reasoning_content` en entrée).
  - Supprimer les champs `null` ou paramètres connus incompatibles selon le modèle.
  - Injecter le vrai header `Authorization: Bearer <FORTYTWO_API_KEY>` côté proxy (clé jamais stockée dans `opencode.json`).
  - **Règle prompt caching** : ne jamais tronquer ni modifier les anciens messages du préfixe.
- [ ] Pass-through SSE :
  - Normaliser/dupliquer `reasoning` ↔ `reasoning_content` dans les deltas SSE si besoin pour OpenCode.
  - Parser passivement `usage` (`prompt_tokens`, `completion_tokens`, `cached_tokens`) et émettre `ProxyUsageEvent`.
- [ ] Tests unitaires (réécriture JSON/SSE) + test d'intégration contre un faux serveur FortyTwo local (vérification streaming, usage, auth locale, non-fuite de clé).

---

### Lot 1B — Process Manager & Config isolée OpenCode
**Fichiers exclusifs** : `src/harness/process.rs`, `src/harness/config.rs`

- [ ] **Détection & diagnostic** : recherche d'`opencode` dans `PATH` (ou `"opencode_path"` depuis `config.json`), lecture de `opencode --version`, détection v1 vs v2, message d'erreur actionnable si absent.
- [ ] **Config isolée dans `<base_dir>/harness/opencode/`** (sans toucher `~/.config/opencode/`) :
  - Génération de `opencode.json` pointant sur `http://127.0.0.1:<port>/v1` + token local du proxy.
  - Déclaration automatique des modèles FortyTwo avec les vraies limites (`262144` / `1048576` contexte, `235929` sortie), `tools: true`, `reasoning: true`, et `variants` alignés sur `EFFORTS`.
  - Règles de permissions V2 selon `PermissionPolicy` (`Strict` / `Ask` / `Auto`).
  - Réglages `compaction` (`keep.tokens`, `buffer`) + propagation optionnelle des serveurs `"mcp"` depuis `config.json`.
  - Génération de `agents/compaction.md` (prompt de compaction strict et structuré : chemins exacts, décisions d'architecture, erreurs actives, contraintes, plan en cours, `temperature: 0.1`).
- [ ] **Cycle de vie processus** :
  - Lancement lazy d'`opencode serve` sur port libre + healthcheck HTTP avec timeout.
  - Capture de `stderr` dans un ring-buffer consultable (`logs()`).
  - Arrêt propre sur `Drop` + **Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)** pour garantir zéro `opencode.exe` zombie même en cas de crash ou fermeture brutale du terminal.
- [ ] Tests unitaires sur la génération de `opencode.json` / `agents/compaction.md` (vérifier absence de clé API réelle, limites exactes, schémas valides) + tests de cycle de vie processus.

---

### Lot 1C — Client HTTP REST + SSE `opencode serve`
**Fichiers exclusifs** : `src/harness/opencode.rs`

- [ ] Implémenter `HarnessClient` pour `opencode serve` (en s'appuyant sur `reqwest` + `serde_json`).
- [ ] Tâche SSE persistante sur `GET /event` avec reconnexion propre et parsing vers `AgentEvent` (texte, reasoning, tool calls, diffs, subagents, permissions, `question.asked`, compaction, fin de tour).
- [ ] Implémenter tous les endpoints REST :
  - `GET /session`, `POST /session`, `GET /session/{id}/message`, `DELETE /session/{id}`
  - `POST /session/{id}/message` (modèle, variant/`reasoningEffort`, mode `plan`/`build`)
  - Annulation d'un tour en cours (`abort`)
  - `POST /session/{id}/revert` (`/undo` avec rollback Git)
  - `POST /session/{id}/fork` (`/fork`)
  - `POST /permission/{id}/reply` (`allow_once` / `allow_session` / `deny`)
  - Réponse aux questions interactives (`question`).
- [ ] Suite de tests complète avec serveur mock HTTP + SSE local (tour complet, tool call, permission, question, revert, fork, déconnexion SSE) — 100% autonome en CI sans binaire OpenCode.

---

### Lot 1D — Améliorations hors-harness (`files.rs` & `api.rs`)
**Fichiers exclusifs** : `src/files.rs`, `src/api.rs`

- [ ] **`src/files.rs`** :
  - Remplacer/compléter le walk manuel + `SKIP_DIRS` par le respect de `.gitignore` (via `ignore`), tout en gardant le confinement strict au workspace (`canonicalize` + `starts_with`), la limite mémoire et les tests de jail existants.
- [ ] **`src/api.rs`** :
  - Permettre de surcharger/ajouter des modèles, tarifs et fenêtres de contexte depuis `config.json` (fallback sur les constantes cataloguées actuelles) pour ne plus devoir recompiler à chaque promo ou nouveau modèle FortyTwo.
  - Auditer le comportement multi-tour des champs `reasoning` / `reasoning_details` selon `docs.fortytwo.network` et exposer un helper propre de normalisation réutilisable si besoin.
  - Tests unitaires pour `.gitignore` + overrides de catalogue/tarifs.

---

### Lot 1E — Composants UI Agent purs (widgets Ratatui isolés)
**Fichiers exclusifs** : `src/ui/agent.rs`, `src/ui/agent_overlays.rs`

- [ ] **`src/ui/agent.rs`** (fonctions pures de rendu prenant `&Theme` et les types de `src/harness/types.rs`) :
  - Rendu d'un `ToolCallItem` replié (1 ligne compacte avec icône d'état animée, nom, cible, delta `+X -Y`, durée) et déplié (arguments, sortie tronquée proprement, bouton/indicateur pliable compatible `FoldKey::Tool`).
  - Rendu de **diff unifié coloré** (lignes `+` vert, `-` rouge, en-têtes `@@` cyan/dim, numéros/contexte lisibles sur tous les thèmes Tender).
  - Rendu compact des sous-agents actifs et de la jauge de contexte (`42k / 262k · 16%` avec changement de couleur au-delà de 75% / 90%).
- [ ] **`src/ui/agent_overlays.rs`** :
  - Modale d'approbation de `PermissionRequest` (nom d'outil, commande complète ou diff coloré, compteur file d'attente `1/N`, footer `[y] Once · [a] Always · [n] Deny`).
  - Modale de `QuestionRequest` (navigation clavier sur options prédéfinies + champ texte libre).
- [ ] Tests de rendu via `ratatui::backend::TestBackend` sur plusieurs largeurs d'écran (étroit 60 cols, standard 120 cols) et thèmes.

**Gate de fin Vague 1** : merge des 5 branches + vérification rapide des coutures par un test cross-lots (`config` 1B → `proxy` 1A → mock FortyTwo ; événements 1C → rendu `TestBackend` 1E ; `usage` 1A → `rates_for` 1D).

---

## Vague 2 — Câblage MVP *(1 agent intégrateur, ou 2A → 2B en séquence courte)*

Objectif : assembler la Vague 1 dans `App` et `ui.rs` pour obtenir un **mode Agent utilisable de bout en bout**. *(Couplage fort `app.rs` ↔ `ui.rs` via `fold_hits`, `modal_rect`, `cache_stable` : éviter 2 agents concurrents ici.)*

### Lot 2A — Câblage logique, commandes & raccourcis
**Fichiers exclusifs** : `src/app/agent.rs` *(nouveau)*, `src/app.rs`, `src/app/commands.rs`, `src/app/palette.rs`, `src/app/stream.rs`, `src/app/input.rs`

- [ ] Orchestration dans `src/app/agent.rs` : démarrage lazy proxy + `opencode serve` sur `/agent`, consommation des `AgentEvent` dans `App::drain()`, mise à jour des stats `session_in`/`session_out`/`session_cached`/`session_cost` depuis `ProxyUsageEvent`.
- [ ] Nouvelles commandes dans `src/app/commands.rs` & `COMMANDS` :
  - `/agent`, `/chat`, `/plan`, `/build`, `/permissions [strict|ask|auto]`, `/harness [status|logs|restart]`.
- [ ] Routage Chat vs Agent :
  - Envoi de message (`send`), `Esc` (abort), `/undo` (`revert`), `/fork` (`fork`), `/new`, `/sessions` (fusion liste `[chat]` + `[agent]`), `/open`, `/delete`.
  - `/export` sur session agent : message explicite non supporté en MVP (complété en Lot 3B).
- [ ] Gestion clavier/souris dans `src/app/input.rs` :
  - Raccourcis modale Permissions (`y` / `a` / `n` / `Esc`), modale Question (`↑/↓`, `Enter`, saisie libre), clic sur `FoldKey::Tool` / `FoldKey::Diff`, bascule `Plan`/`Build`.
- [ ] Entrées Palette (`Ctrl+P`) dans `src/app/palette.rs` + arrêt propre du harness dans `App::quit()`.

### Lot 2B — Câblage rendu TUI principal
**Fichiers exclusifs** : `src/ui.rs`, `src/ui/overlays.rs`

- [ ] Header & Footer (`src/ui.rs`) : badge `[CHAT]` / `[AGENT · BUILD]` / `[AGENT · PLAN]`, jauge contexte, indicateur compaction en cours.
- [ ] Transcript (`src/ui.rs`) : intégration des blocs `ToolCallItem` (via `src/ui/agent.rs`) et enregistrement des zones cliquables `FoldKey::Tool` / `FoldKey::Diff`.
- [ ] Overlays (`src/ui/overlays.rs`) :
  - Branchement de `draw_permission_overlay` et `draw_question_overlay` (prioritaires en haut de la pile de rendu).
  - Session picker (`Ctrl+O`) : badges `[chat]` / `[agent]` et filtre rapide.
  - Mise à jour de `HELP_KEYS` (`F1`) avec les raccourcis agent.

**Critère de fin Vague 2 (MVP complet)** : test manuel réel en TUI sur FortyTwo (`/agent` → lecture/édition fichier → approbation diff → `cargo test` → `/undo` → `/fork` → `/chat` → `/quit` sans process zombie).

---

## Vague 3 — Compaction maîtrisée, CLI, Polish & Ouverture ACP *(5 agents en parallèle)*

### Lot 3A — Compaction maîtrisée (`/handoff`) & config MCP
**Fichiers exclusifs** : `src/app/handoff.rs` *(nouveau)*, `src/harness/config.rs` *(affinage compaction/MCP)*

- [ ] Commande `/handoff` : génère un résumé d'état structuré (fichiers touchés, invariants, bugs ouverts, prochaines étapes) et ouvre une nouvelle session agent propre pré-amorcée avec ce brief.
- [ ] Toast préventif discret quand la jauge contexte dépasse 75% (propose `/handoff` avant la compaction auto).
- [ ] Affinage du template `agents/compaction.md` testé sur DeepSeek V4.1 et Qwen 3.8 + validation de la propagation `"mcp"` depuis `config.json`.

### Lot 3B — Export Markdown Agent & Snapshots TUI
**Fichiers exclusifs** : `src/history.rs`, `src/snapshot.rs`

- [ ] Étendre l'export Markdown (`src/history.rs`) pour supporter les sessions agent (blocs `<details>` pour le reasoning, les tool calls et les diffs).
- [ ] Ajouter une scène `--snapshot` / `--preview` Mode Agent (tool calls + diff + overlay permission) dans `src/snapshot.rs` pour illustrer le `README.md`.

### Lot 3C — Mode CLI non-interactif (`--agent --once`)
**Fichiers exclusifs** : `src/cli.rs`, `src/cli/answer.rs`, `src/cli/commands.rs`

- [ ] Support de `tender --agent --once "<prompt>"` (avec streaming console des actions outils et politique de permissions explicite par flag : lecture seule par défaut, `--allow-edits` / `--yolo` requis pour écrire ou exécuter du shell).
- [ ] Arrêt garanti du proxy + sous-processus à la fin de la commande ou sur `Ctrl+C`.

### Lot 3D — Adaptateur ACP optionnel *(multi-harness)*
**Fichiers exclusifs** : `src/harness/acp.rs`

- [ ] Implémenter `HarnessClient` par-dessus le protocole **ACP** (JSON-RPC sur `stdio`) pour pouvoir brancher `goose acp` (ou tout autre agent ACP) derrière la même UI Tender et le même proxy local FortyTwo.
- [ ] Tests unitaires sur un faux serveur ACP en pipe mémoire.

### Lot 3E — Tests E2E, CI & Documentation
**Fichiers exclusifs** : `tests/*`, `.github/workflows/ci.yml`, `README.md`

- [ ] Tests d'intégration E2E (proxy + mock `opencode serve` + état `App`) dans `tests/`.
- [ ] Vérifier la CI (`.github/workflows/ci.yml`) sur Windows/Linux/macOS (`cargo test`, `cargo clippy --all-targets`, zéro dépendance à un binaire OpenCode externe).
- [ ] Mettre à jour `README.md` (mode `/agent` optionnel, installation d'OpenCode, nouvelles commandes, raccourcis, sécurité/permissions, nouvelles captures).

---

## Résumé du contrôle d'ownership (anti-conflits)

| Vague | Lot | Fichiers exclusifs | Dépend de |
| :--- | :--- | :--- | :--- |
| **0** | **0** | `Cargo.toml`, `src/main.rs`, `src/harness/mod.rs`, `src/harness/types.rs`, `src/ui.rs` (stubs `mod`), `src/app.rs` (socle), `tests/fixtures/` | — |
| **1** | **1A** | `src/proxy.rs` | Vague 0 |
| **1** | **1B** | `src/harness/process.rs`, `src/harness/config.rs` | Vague 0 |
| **1** | **1C** | `src/harness/opencode.rs` | Vague 0 |
| **1** | **1D** | `src/files.rs`, `src/api.rs` | Vague 0 |
| **1** | **1E** | `src/ui/agent.rs`, `src/ui/agent_overlays.rs` | Vague 0 |
| **2** | **2A** | `src/app/*` | Gate Vague 1 |
| **2** | **2B** | `src/ui.rs`, `src/ui/overlays.rs` | 2A *(ou même agent)* |
| **3** | **3A** | `src/app/handoff.rs`, `src/harness/config.rs` | Vague 2 |
| **3** | **3B** | `src/history.rs`, `src/snapshot.rs` | Vague 2 |
| **3** | **3C** | `src/cli.rs`, `src/cli/*` | Vague 2 |
| **3** | **3D** | `src/harness/acp.rs` | Vague 2 |
| **3** | **3E** | `tests/*`, `.github/workflows/ci.yml`, `README.md` | Vague 2 |
