# Plan de développement - Tender + Agent Harness (parallélisable multi-agents)

Ce document découpe la feuille de route de **Tender** en **vagues (DAG) et lots à fichiers disjoints**, pour que plusieurs agents (ou worktrees) travaillent **en parallèle sans conflits de merge**.

La mécanique (Draft PR, freeze de `types.rs`, qui merge) est dans [`.agents/workflows/multi-agent.md`](.agents/workflows/multi-agent.md). Ce fichier décrit **quoi construire**, pas comment se coordonner.

---

## État du code (constaté dans l'arbre, pas spéculé)

Rien du harness n'existe encore. Un lot Vague 1 qui suppose `src/proxy.rs` ou `src/harness/` déjà là est hors-sujet tant que Vague 0 n'est pas sur `main`.

| Constat | Où |
| :--- | :--- |
| Modules binaires | [`src/main.rs`](src/main.rs) : `api`, `app`, `cli`, `files`, `history`, `runtime`, `snapshot`, `text`, `theme`, `ui`. Pas de `proxy` / `harness`. Pas de dossier `tests/`. |
| Dépendances | [`Cargo.toml`](Cargo.toml) : `serde_json` uniquement (pas de `serde` derive). Tokio : `macros`, `rt-multi-thread`, `signal`, `sync`, `time`. [`src/runtime.rs`](src/runtime.rs) appelle déjà `enable_all()`. |
| Gros fichiers | `src/app.rs` ~89 KB, `src/ui.rs` ~59 KB, `src/app/input.rs` ~57 KB, `src/ui/overlays.rs` ~56 KB. |
| `FoldKey` | Un seul variant : `Code(usize, usize)` dans [`src/app.rs`](src/app.rs). Le clic fold dans [`src/app/input.rs`](src/app/input.rs) ne gère que ce variant. |
| Commandes / aide | `COMMANDS: [(&str, &str); 22]`, `HELP_KEYS: [(&str, &str); 18]`. Ajouter une entrée change la taille du tableau. |
| Drain / Drop | `App::drain` lit `rx` + `chat_rx`. `Drop` abort `chat_job` et `models_job` seulement. |
| `/undo` / `/fork` | Locaux : truncate du dernier tour user + restore prompt, et clone JSON de `Conversation` ([`src/app/commands.rs`](src/app/commands.rs)). **Pas** un revert Git OpenCode. |
| Requête chat | Top-level `"reasoning_effort"` déjà dans [`src/api.rs`](src/api.rs) `run_chat`. Jamais d'objet imbriqué `reasoning: { effort }`. |
| SSE usage | `usage.prompt_tokens`, `usage.completion_tokens`, `usage.prompt_tokens_details.cached_tokens` (pas `usage.cached_tokens` au premier niveau). |
| SSE reasoning | `delta.reasoning` **ou** `delta.reasoning_content` (déjà dans `parse_chat_value`). |
| Replay multi-tour | `App::transcript()` ([`src/app/stream.rs`](src/app/stream.rs)) renvoie `role` + `content` seulement. Le reasoning n'est **pas** renvoyé à l'API en mode chat. |
| Trim contexte chat | `api::trim_chat_messages` enlève les plus anciens messages après le system. C'est le mode chat Tender. La règle proxy « ne pas muter le préfixe » s'applique aux requêtes **OpenCode → FortyTwo**, pas à ce trim. |
| `@file` / gitignore | `git ls-files --cached --others --exclude-standard -z` déjà utilisé. Le fallback `visit()` ignore seulement `SKIP_DIRS` (`.git`, `target`, `node_modules`, …), pas un vrai `.gitignore`. |
| `config.json` | `history::save_settings` **fusionne** les clés. `Prefs::from_settings` ignore les inconnues. Ajouter `opencode_path` etc. est rétro-compatible tant que `settings_patch()` ne les écrase pas. Schéma actuel : `config.example.json` + `api_key` / `endpoint` / `setup_complete` / `system_prompt` / `draft` côté runtime. |
| Overlays | Pile dans [`src/ui.rs`](src/ui.rs) `draw` : help, palette, session picker, stats, choice menu, setup. `modal_open()` ne connaît pas encore de modale permission/question. |
| Snapshots | 10 scènes dans [`src/snapshot.rs`](src/snapshot.rs). `--preview` n'accepte que `welcome` et `conversation`. |
| CI | [`.github/workflows/ci.yml`](.github/workflows/ci.yml) : `ubuntu-latest`, `windows-latest`, `macos-latest` ; `fmt`, `clippy -D warnings`, `test --locked`. Aucun binaire OpenCode. |
| Viewports | `draw_guard` si `width < 40` ou `height < 14`. Aucun test `24x8` / `40x10` / `70x20` aujourd'hui. |

---

## Architecture retenue

### Principes directeurs
1. **Mode Chat natif intact** : `src/api.rs` et `history/*.json` restent autonomes. Pas de dépendance à OpenCode pour chatter.
2. **Mode Agent optionnel via `opencode serve` (HTTP REST + SSE)** :
   - Cible : tools, permissions, questions, sous-agents, `/undo` harness (revert Git OpenCode, distinct du `/undo` chat actuel), `/fork` harness, changement modèle/effort par tour, liste de sessions.
   - Réutilise `reqwest` + `tokio` + `serde_json` déjà là. Les routes exactes ne sont **pas** gelées ici, elles sortent du spike Vague 0.
3. **Mini proxy HTTP local (`127.0.0.1:<port>`)** entre OpenCode et `https://api.fortytwo.network/v1` :
   - Normalise pour FortyTwo (déjà vrai côté chat : `reasoning_effort` top-level).
   - Injecte `Authorization: Bearer` avec la clé Tender (`FORTYTWO_API_KEY` ou `config.json`). Jamais dans `opencode.json`.
   - Relaye `usage` vers les compteurs existants `session_in` / `session_out` / `session_cached` / `session_cost` (`/cost`, F2).
4. **Trait `HarnessClient` + `AgentEvent`** : le TUI ne parle pas OpenCode. Un adaptateur ACP (Goose) est **Vague 4**, après un MVP Agent réellement utilisé, pas Vague 3.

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
│  │  • Collecte usage (F2 / /cost)            │                    │  │
│  └────────────────▲──────────────────────────┼────────────────────┘  │
└───────────────────┼──────────────────────────┼───────────────────────┘
                    │ /v1/chat/completions     │
                    │                          ▼
                    │           ┌──────────────────────────┐
                    └───────────┤  opencode serve (enfant) │
                                │  • Tools, MCP, Git undo  │
                                │  • Config isolée Tender  │
                                └──────────────────────────┘
```

---

## Graphe de parallélisme (DAG)

```text
Vague 0 (1 agent, séquentiel, bloquant)
  0A spike fixtures OpenCode (gate dur)
  0B Cargo.toml + stubs + types gelés + tests de contrat
       │
       ▼
Vague 1 (5 agents en parallèle, 0 fichier partagé)
  ├─ 1A proxy          src/proxy.rs
  ├─ 1B process/config src/harness/process.rs, config.rs
  ├─ 1C client SSE     src/harness/opencode.rs
  ├─ 1D files + rates  src/files.rs, src/api.rs (hors helpers déjà extraits)
  └─ 1E widgets UI     src/ui/agent.rs, src/ui/agent_overlays.rs
       │
       ▼
Lot 1F (1 agent intégrateur)  tests/seams.rs
       │
       ▼
Vague 2 (1 agent, séquence courte, jamais 2 agents sur app.rs/ui.rs)
  2A1 agent.rs + drain/quit
  2A2 commandes + palette
  2A3 input modales / folds
  2B  ui.rs + overlays.rs
       │
       ▼  MVP Agent
Vague 3 (4 agents en parallèle)
  ├─ 3A /handoff          src/app/handoff.rs
  ├─ 3B export + snapshot src/history.rs, src/snapshot.rs
  ├─ 3C CLI --agent       src/cli.rs, src/cli/*
  └─ 3E E2E + CI + README tests/* (sauf tests/seams.rs), ci.yml, README.md

Vague 4 (plus tard, pas avant usage réel du MVP)
  └─ 3D/4 ACP             src/harness/acp.rs
```

### Invariants partagés (non négociables)

- **Ownership** : un lot = ses fichiers exclusifs. Contrat bloquant → [contract PR](.agents/workflows/multi-agent.md), pas un contournement.
- **Auth proxy (1A ↔ 1B)** : jeton local uniquement dans `Authorization: Bearer <local_token>`. Pas de header custom.
- **`AgentEvent` (1C ↔ 1E ↔ 2A)** : `TextDelta` / `ReasoningDelta` = fragments à concaténer. `ToolUpdated(ToolCallItem)` = snapshot complet remplacé par `id`, jamais concaténé.
- **`config.json` (1B ↔ 1D ↔ 2A)** : clés **optionnelles** ajoutées par merge : `opencode_path` (string), `permission_policy` (`"strict" | "ask" | "auto"`), `mcp` (objet), `model_overrides` (objet `model_id -> { context, input, cached, output }`). `settings_patch()` dans `app.rs` ne doit pas les supprimer. `Prefs` continue d'ignorer les inconnues.
- **Prompt cache proxy (1A)** : ne pas tronquer ni réécrire les anciens messages du préfixe OpenCode. Ne pas confondre avec `trim_chat_messages` du mode chat.
- **Helper FortyTwo unique** : 1A **réutilise** les fonctions extraitees en Vague 0 depuis `src/api.rs` (usage, reasoning delta, `reasoning_effort`). Interdit de recopier `parse_chat_value`.
- **Validation** : chaque lot passe `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked` **seul** avant de demander le merge.
- **Pas de binaire OpenCode en CI** : mocks HTTP/SSE uniquement.

---

## Vague 0 - Spike, puis contrats gelés *(1 agent, bloquant)*

Objectif : **vérifier** `opencode serve`, puis geler des types que 5 agents peuvent compiler sans se marcher dessus.

**Fichiers possédés** : `Cargo.toml`, `Cargo.lock`, `src/main.rs`, `src/harness/mod.rs`, `src/harness/types.rs`, `src/proxy.rs` (types + stubs), `src/api.rs` *(extraction de helpers, pas le catalogue)*, `src/ui.rs` *(uniquement `mod agent; mod agent_overlays;`)*, `src/ui/agent.rs` et `src/ui/agent_overlays.rs` *(signatures + `unimplemented` / rendu vide compilable)*, `src/app.rs` *( `AgentState` + élargir `FoldKey` + champ sur `App` avec défauts)*, `tests/fixtures/` + tests de désérialisation à côté des types.

Ne pas extraire `clipboard.rs` « pour alléger » dans ce lot. Refactor hors contrats = autre branche (voir backlog).

### Gate 0A, dur : fixtures réelles

Sans traces capturées, **on n'ouvre pas Vague 1**.

- [ ] Installer / détecter `opencode` (PATH). Noter la version (`opencode --version`) dans `tests/fixtures/README.md`.
- [ ] Lancer `opencode serve` et capturer **au moins** : création de session, tour avec texte, tour avec tool call, permission, question, événement SSE brut, un 4xx si possible.
- [ ] Déposer les JSON/SSE **tels quels** sous `tests/fixtures/opencode/` (pas « nettoyés » pour faire plaisir au parser).
- [ ] Dresser la **liste réelle des routes** utilisées. La liste ci-dessous est une **hypothèse de travail**, à remplacer par la réalité du spike :

```text
# Hypothèse, à confirmer ou barrer dans tests/fixtures/README.md
GET  /event
GET  /session
POST /session
GET  /session/{id}/message
POST /session/{id}/message
DELETE /session/{id}
POST /session/{id}/abort          # nom réel inconnu tant que 0A n'a pas capturé
POST /session/{id}/revert
POST /session/{id}/fork
POST /permission/{id}/reply
# question: route réelle inconnue
```

- [ ] Si OpenCode est absent sur la machine : **stop**. Ne pas inventer des payloads. Le lot Vague 0 reste ouvert.

### 0B, seulement après 0A

- [ ] **`Cargo.toml`**
  - Tokio : ajouter `net`, `io-util`, `process` (le runtime a déjà `enable_all()`).
  - Ajouter `serde` avec `derive` (aujourd'hui seul `serde_json` est là, insuffisant pour des types forts).
  - Ajouter `ignore` maintenant pour que Vague 1D ne touche pas le lockfile. Inutilisé jusqu'à 1D, acceptable.
- [ ] **Stubs compilables**
  - `src/main.rs` : `mod proxy;` `mod harness;`
  - `src/harness/mod.rs` : `types`, `config`, `process`, `opencode` (pas `acp`).
  - `src/ui.rs` : `mod agent; mod agent_overlays;` collés à `mod markdown; mod overlays;`. Rien d'autre dans `ui.rs`.
- [ ] **Helpers FortyTwo extraits dans `src/api.rs`** (pub(crate) ou `pub`, testés avec les tests SSE déjà présents) :
  - Parser usage : `prompt_tokens` + `completion_tokens` + `prompt_tokens_details.cached_tokens`, et fallback si un jour `cached_tokens` est au premier niveau.
  - Parser reasoning delta : `reasoning` ou `reasoning_content`.
  - Normaliseur de body POST : objet `reasoning: { effort }` → `reasoning_effort` top-level, drop des `null` connus dangereux. Le chat actuel n'en a pas besoin (il émet déjà le bon champ), le proxy si.
- [ ] **Types dans `src/harness/types.rs`** : types forts, pas de `Value` aux frontières publiques. Minimum : `ProxyUsageEvent`, `ProxyConfig`, `ProxyHandle`, `AgentMode`, `PermissionPolicy`, `PermissionDecision`, `ToolCallStatus`, `ToolCallItem`, `PermissionRequest`, `QuestionRequest`, `AgentSessionSummary`, `AgentMessage`, `AgentEvent`, trait `HarnessClient`. Chaque type qui arrive du JSON OpenCode a un test `from_slice` contre `tests/fixtures/opencode/`.
- [ ] **`AgentState`** sur `App` : mode Chat/Agent, `session_id`, file de `PermissionRequest`, `QuestionRequest` active, statut harness, jauge contexte, logs. Défauts = mode Chat, rien d'actif, pour que le TUI actuel ne change pas.
- [ ] **`FoldKey`** : garder `Code(usize, usize)`, ajouter `Reasoning(usize)`, `Tool(usize, usize)`, `Diff(usize, usize)`. Mettre à jour le `match` dans `src/app/input.rs` avec des branches no-op pour les nouveaux variants (sinon `non_exhaustive` / non-compilable). Ne pas implémenter le clic tool ici.
- [ ] Signatures publiques de rendu dans `src/ui/agent.rs` / `src/ui/agent_overlays.rs` (fonctions pures, `&Theme`, types harness). Corps = widget vide ou `Paragraph` placeholder, **testé** au `TestBackend` pour ne pas paniquer.

**Critère de fin Vague 0** : `cargo test --locked` vert, fixtures versionnées, `tests/fixtures/README.md` liste les routes **observées**, helpers FortyTwo testés, prêt pour fan-out Vague 1.

---

## Vague 1 - Cœur en parallèle *(5 agents, zéro fichier partagé)*

Tous lisent `src/harness/types.rs` et les helpers `api` en **lecture seule**.

### Lot 1A - Mini proxy HTTP local
**Fichiers exclusifs** : `src/proxy.rs` (implémentation derrière les types Vague 0)

- [ ] `tokio::net::TcpListener` sur `127.0.0.1:0`.
- [ ] Auth locale Bearer, sinon `401`.
- [ ] Relai `GET /v1/models` et `POST /v1/chat/completions` (SSE chunk par chunk + JSON).
- [ ] Appeler le normaliseur Vague 0, injecter la vraie clé FortyTwo, **ne pas** muter le préfixe de messages.
- [ ] Pass-through SSE : réutiliser le parser usage/reasoning Vague 0, émettre `ProxyUsageEvent`. Dupliquer `reasoning` ↔ `reasoning_content` seulement si les fixtures 0A le montrent nécessaire pour OpenCode.
- [ ] Tests : réécriture JSON/SSE + faux serveur FortyTwo (streaming, usage, 401, la clé FortyTwo n'apparaît pas dans les logs / la config).

### Lot 1B - Process manager & config isolée OpenCode
**Fichiers exclusifs** : `src/harness/process.rs`, `src/harness/config.rs`

- [ ] Détection : `PATH` ou `opencode_path`, `opencode --version`, message actionnable si absent. v1 vs v2 seulement si le spike 0A l'a distingué.
- [ ] Config dans `<base_dir>/harness/opencode/` (pas `~/.config/opencode/`) :
  - `opencode.json` → `http://127.0.0.1:<port>/v1` + token local (pas `FORTYTWO_API_KEY`).
  - Modèles : fenêtres déjà dans le code, `CONTEXT_TOKENS = 262_144`, `DEEPSEEK_CONTEXT_TOKENS = 1_048_576`, `MAX_OUTPUT_TOKENS = 235_929`, variants alignés sur `EFFORTS` (`none` … `max`).
  - Permissions V2 selon `PermissionPolicy` si 0A confirme le schéma, sinon le schéma capturé.
  - `compaction` + passthrough `"mcp"` depuis `config.json`.
  - `agents/compaction.md` généré (chemins, décisions, erreurs, plan, température basse).
- [ ] Cycle de vie : `opencode serve` lazy, healthcheck, stderr ring-buffer (`logs()`), `Drop` propre. **Windows** : Job Object `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Unix : groupe de process / kill du child. Tester au moins le `Drop` avec un binaire factice, pas `opencode` réel.
- [ ] Tests unitaires de génération JSON (pas de clé API, limites exactes).

### Lot 1C - Client REST + SSE
**Fichiers exclusifs** : `src/harness/opencode.rs`

- [ ] `HarnessClient` pour les **routes confirmées par 0A**, pas pour la liste hypothétique du plan.
- [ ] Tâche SSE persistante, reconnexion, mapping vers `AgentEvent`.
- [ ] Tests avec serveur mock chargé depuis `tests/fixtures/opencode/` : tour, tool, permission, question, revert, fork, drop SSE. CI sans binaire OpenCode.

### Lot 1D - Hors-harness (`files.rs` & catalogue)
**Fichiers exclusifs** : `src/files.rs`, `src/api.rs` *(catalogue / `rates_for` / `context_window_for` seulement, **pas** les helpers extraits en 0B)*

- [ ] **`files.rs`** : le fallback `visit()` doit respecter `.gitignore` (crate `ignore` déjà au lockfile). Garder jail `canonicalize` + `starts_with`, `MAX_FILES` / `MAX_BYTES`, tests `tender-jail-*` existants.
- [ ] **`api.rs`** : `model_overrides` depuis `config.json` (merge par-dessus les constantes `DEEPSEEK_RATES` / `QWEN_RATES` / `NEMOTRON_RATES`). Inconnu payant reste le fallback Qwen actuel.
- [ ] Ne pas réécrire le parseur SSE. S'il manque un cas FortyTwo, contract PR sur les helpers 0B.

### Lot 1E - Widgets Agent purs
**Fichiers exclusifs** : `src/ui/agent.rs`, `src/ui/agent_overlays.rs` (corps ; signatures déjà en 0B)

- [ ] `ToolCallItem` replié / déplié, compatible `FoldKey::Tool`.
- [ ] Diff unifié coloré (`FoldKey::Diff`).
- [ ] Sous-agents + jauge `42k / 262k` (seuils 75% / 90%).
- [ ] Modale `PermissionRequest` : `[y] Once · [a] Always · [n] Deny`, file `1/N`.
- [ ] Modale `QuestionRequest` : flèches + texte libre.
- [ ] `TestBackend` 60 cols et 120 cols, plus un cas étroit qui ne panique pas. `40x10` est sous le `draw_guard` actuel (`< 40` × `< 14`) : tester le widget **isolé**, pas `ui::draw` complet à 24×8.

---

## Lot 1F - Coutures *(1 agent, bloquant Vague 2)*

**Fichiers exclusifs** : `tests/seams.rs`, éventuellement `tests/common/mod.rs`

Personne d'autre ne possède `tests/` avant 3E. 1F **crée** ce dossier.

- [ ] 1B config → 1A proxy → faux FortyTwo (auth locale, usage, pas de fuite de clé).
- [ ] 1C événements fixture → 1E `TestBackend`.
- [ ] `ProxyUsageEvent` → `rates_for` (éventuellement overridé par 1D).
- [ ] Si une couture casse : contract PR ou correctif **dans le lot propriétaire**, pas un fork des types dans `tests/`.

**Gate** : 1F vert sur `main` avant 2A1.

---

## Vague 2 - Câblage MVP *(un seul agent, 4 PRs séquentiels)*

Couplage réel aujourd'hui : `fold_hits` / `fold_keys` / `cache_folds` / `cache_stable` / `cache_width` / `modal_rect` / `modal_open()` partagés entre [`src/app.rs`](src/app.rs), [`src/app/input.rs`](src/app/input.rs) et [`src/ui.rs`](src/ui.rs). Deux agents ici = conflits garantis.

### Lot 2A1 - État agent, drain, quit
**Fichiers** : `src/app/agent.rs` (nouveau), `src/app.rs` (champ + `drain` + `Drop` / `quit` seulement)

- [ ] Lazy proxy + `opencode serve` sur `/agent`.
- [ ] Consommer `AgentEvent` dans `drain()` (nouveau channel, à côté de `chat_rx`).
- [ ] `ProxyUsageEvent` → `session_in` / `session_out` / `session_cached` / `session_cost` (même formule que [`src/app/stream.rs`](src/app/stream.rs)).
- [ ] Arrêt harness dans `quit` / `Drop` (en plus des `JoinHandle` chat/models existants).

### Lot 2A2 - Commandes et palette
**Fichiers** : `src/app/commands.rs`, `src/app/palette.rs`, `src/app.rs` (`COMMANDS` length only)

- [ ] `/agent`, `/chat`, `/plan`, `/build`, `/permissions [strict|ask|auto]`, `/harness [status|logs|restart]`. Agrandir le tableau `COMMANDS` (aujourd'hui 22).
- [ ] Routage : `send` / `Esc` abort / `/undo` / `/fork` / `/new` / `/sessions` / `/open` / `/delete` selon le mode. En mode Agent, `/undo` et `/fork` appellent le harness (revert/fork OpenCode). En mode Chat, **comportement actuel inchangé**.
- [ ] `/export` agent : message « non supporté en MVP » (3B).
- [ ] Entrées palette `Ctrl+P`.

### Lot 2A3 - Input modales et folds
**Fichiers** : `src/app/input.rs`

- [ ] Permissions `y` / `a` / `n` / `Esc`. Question `↑/↓`, `Enter`, saisie libre.
- [ ] Clic `FoldKey::Tool` / `FoldKey::Diff` (les no-op de Vague 0 deviennent réels).
- [ ] `modal_open()` doit inclure ces modales pour que les clics transcript ne passent pas à travers (aujourd'hui : help, palette, setup, stats, session picker, choice).

### Lot 2B - Rendu TUI
**Fichiers** : `src/ui.rs`, `src/ui/overlays.rs`

- [ ] Header : badge `[CHAT]` / `[AGENT · BUILD]` / `[AGENT · PLAN]`, jauge, compaction.
- [ ] Transcript : blocs 1E, zones `FoldKey::Tool` / `Diff`. Invalider `cache_stable` quand un tool snapshot change (le cache actuel ne connaît que `pending` assistant).
- [ ] Overlays permission / question **au-dessus** de la pile actuelle (setup reste last among existing, les nouvelles modales doivent gagner). Footer `HELP_KEYS` (aujourd'hui 18 entrées).
- [ ] Session picker : badges `[chat]` / `[agent]`.

**Critère MVP** : test manuel TUI réel, FortyTwo + OpenCode : `/agent` → edit fichier → approbation → commande → `/undo` harness → `/fork` harness → `/chat` → `/quit` sans `opencode.exe` zombie (Job Object / kill group).

---

## Vague 3 - Polish *(4 agents, après MVP)*

### Lot 3A - `/handoff`
**Fichiers exclusifs** : `src/app/handoff.rs` seulement

- [ ] Résumé structuré + nouvelle session agent pré-amorcée.
- [ ] Toast jauge > 75%.
- [ ] **Ne pas** réécrire `src/harness/config.rs`. Si le template `compaction.md` de 1B est insuffisant : contract PR, ou paramètres déjà exposés par 1B (`keep.tokens`, `buffer`, `mcp`).

### Lot 3B - Export Markdown Agent & snapshots
**Fichiers exclusifs** : `src/history.rs`, `src/snapshot.rs`

- [ ] Export : `<details>` reasoning / tools / diffs. Champs JSON inconnus déjà ignorés au load (parser manuel sur `Value`).
- [ ] Scène `--preview` / `--snapshot` agent. Aujourd'hui `preview()` n'accepte que `welcome` | `conversation` : étendre ce match.

### Lot 3C - CLI `--agent --once`
**Fichiers exclusifs** : `src/cli.rs`, `src/cli/answer.rs`, `src/cli/commands.rs`

- [ ] `tender --agent --once "<prompt>"`. Lecture seule par défaut, `--allow-edits` / `--yolo` pour écrire / shell.
- [ ] Stop proxy + child sur fin ou Ctrl+C.

### Lot 3E - E2E, CI, README
**Fichiers exclusifs** : `tests/*` sauf `tests/seams.rs`, `.github/workflows/ci.yml`, `README.md`

- [ ] E2E proxy + mock serve + `App` (sans dupliquer 1F, l'étendre).
- [ ] CI toujours sans binaire OpenCode.
- [ ] README : `/agent` optionnel, install OpenCode, commandes, permissions, captures.

---

## Vague 4 - ACP (reporté)

**Lot 3D déplacé ici.** `src/harness/acp.rs` n'est déclaré **ni** dans Vague 0 ni dans Vague 3. Le trait `HarnessClient` suffit. On n'écrit l'adaptateur Goose que lorsque le MVP OpenCode a servi à quelqu'un.

---

## Résumé d'ownership

| Vague | Lot | Fichiers exclusifs | Dépend de |
| :--- | :--- | :--- | :--- |
| **0** | **0A+0B** | `Cargo.toml`, `Cargo.lock`, `src/main.rs`, `src/harness/*` (mod + types), stubs `proxy` / `ui/agent*`, extraction helpers `src/api.rs`, `AgentState` + `FoldKey` dans `src/app.rs` + match no-op `input.rs`, `tests/fixtures/` | - |
| **1** | **1A** | `src/proxy.rs` (impl) | Vague 0 |
| **1** | **1B** | `src/harness/process.rs`, `src/harness/config.rs` | Vague 0 |
| **1** | **1C** | `src/harness/opencode.rs` | Vague 0 + routes 0A |
| **1** | **1D** | `src/files.rs`, `src/api.rs` (catalogue seulement) | Vague 0 |
| **1** | **1E** | `src/ui/agent.rs`, `src/ui/agent_overlays.rs` | Vague 0 |
| **1F** | **1F** | `tests/seams.rs` | lots 1A-1E mergés |
| **2** | **2A1** | `src/app/agent.rs`, `src/app.rs` (drain/Drop) | 1F |
| **2** | **2A2** | `src/app/commands.rs`, `src/app/palette.rs`, `COMMANDS` | 2A1 |
| **2** | **2A3** | `src/app/input.rs` | 2A2 |
| **2** | **2B** | `src/ui.rs`, `src/ui/overlays.rs` | 2A3 |
| **3** | **3A** | `src/app/handoff.rs` | Vague 2 |
| **3** | **3B** | `src/history.rs`, `src/snapshot.rs` | Vague 2 |
| **3** | **3C** | `src/cli.rs`, `src/cli/*` | Vague 2 |
| **3** | **3E** | `tests/*` sauf seams, `ci.yml`, `README.md` | Vague 2 |
| **4** | **ACP** | `src/harness/acp.rs` | MVP utilisé |
