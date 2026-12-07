# FM Tactic Scout

Finds the best players for each position of a Football Manager 27 tactic, straight from the save you have loaded in the game. It reads FM27's memory (read-only), scores every player against the key attributes of each slot's in- and out-of-possession roles, and can export the players you pick as an FM27 shortlist.

It also learns from your own career: take snapshots of older saves, compare them with today's, and use what it learns to project how youngsters will develop (PCA and future role score).

Windows only. Needs FM27 running with a save loaded.

## Build

Requires Rust 1.85+ (edition 2024).

```
cargo build --release
```

The binary is `target\release\fm-tactic-scout.exe`.

## Browser UI

```
fm-tactic-scout --gui              # serves http://127.0.0.1:8765/ and opens your browser
fm-tactic-scout --gui --port 9000  # another port
fm-tactic-scout --gui --no-browser # don't open the browser
```

- **Tactic:** pick any `.fmf` from `Documents\Sports Interactive\Football Manager 27\tactics`.
- **Pitch / suggested XI:** for each position, the best player of your squad not already used elsewhere, with the XI average. Green shows how much the best market option would improve the starter. Open a player in a list and use *Put in XI as* to simulate changes.
- **My squad / Market:** ranked lists per position, with filters for familiarity, max age, min CA, min PA, max value and women's football. The market excludes your own club.
- **PCA and Future columns:** see [Career history](#career-history-pca-and-future-score) below. Tick **Rank by future (PCA)** to sort by the projected role score.
- **Shortlist:** open a player, press *Add to shortlist*, then *Export to FM*. The file goes to FM27's `shortlists` folder (existing files are never overwritten). In FM: Scouting → Shortlist → Load shortlist.
- **Reload memory:** re-reads the game after you advance days or load another save.
- Portuguese and English interface.

The server only listens on `127.0.0.1`.

## Command line

```
fm-tactic-scout <tactic.fmf> [options]
```

Prints, for every slot of the tactic, the key attributes and the top players.

| Option | Meaning |
|---|---|
| `--top N` | players per slot (default 5) |
| `--min-pos N` | minimum position familiarity 1-20 for the slot (default 15) |
| `--max-age N` | maximum age |
| `--min-ca N` / `--min-pa N` | minimum current / potential ability |
| `--max-value N` | maximum value |
| `--club TEXT` | only clubs whose name contains TEXT (accents ignored) |
| `--women` | women's football instead of men's |
| `--future` | rank by the projected role score (needs a `--compare` first) |
| `--shortlist NAME` | export the players listed (top N of every slot) as an FM27 shortlist |
| `--player NAME` | attributes, positions, PCA and fit for every slot of players matching NAME |
| `--meta` | FM27 engine meta: Acceleration, Pace and Strength count as key attributes (weight 2) in every outfield slot |
| `--uids 1,2,3 --shortlist NAME` | export exactly these players (uid from `--player`) as an FM27 shortlist; no tactic or running game needed |
| `--read-shortlist NAME` | list the player ids of a shortlist in FM27's shortlists folder (or a full path); no game needed |
| `--tactic-only` | just print the tactic's slots, without reading FM |

Examples:

```
fm-tactic-scout "The Pioneer 4231.fmf" --max-age 19 --min-pa 165 --top 8
fm-tactic-scout "The Pioneer 4231.fmf" --club "bayern"
fm-tactic-scout "The Pioneer 4231.fmf" --player "stephane rose"
```

Columns: `CA/PA`, `PCA` (projected CA), `Pos` (familiarity with the slot's position), `Score` (role score today, 1-20), `Fut` (role score at PCA), `Value`, `Pro/Amb` (hidden Professionalism / Ambition), `Ends` (contract end year). `--player` also shows the weekly wage (in euros), contract end date and FM's unique id (`uid`).

## Staff search

```
fm-tactic-scout --staff tactical --exclude "bayern" --top 10   # the market
fm-tactic-scout --staff scout --club "bayern"                  # your own staff
fm-tactic-scout --staff scout --nation brasil --exclude bayern # scouts who know Brazil
fm-tactic-scout --staff-name "westermann"                      # one person in full
```

Ranks staff for a job by the attributes it uses. Jobs: `td` (technical director), `loans`, `assistant`, `attacking`, `defending`, `possession`, `tactical`, `technical`, `fitness`, `goalkeeping`, `setpieces`, `youth`, `scout`, `physio`, `sportsscience`, `analyst`, `dof`, `manager`, `all`.

- Only people FM rates 15+ for that job are listed (column `Fun`), so a manager with great judging attributes doesn't show up as a scout. FM's "Preferred Jobs" list isn't in memory; the job rating is the closest proxy.
- The score weights the job's attributes (a coaching area counts 3×, plus Determination, Authority and Motivating). It's a heuristic, not FM's exact star rating.
- `--staff-name` shows all 24 attributes with FM27's labels (1-3 Inadequado, 4-6 Razoável, 7-9 Competente, 10-11 Mediano, 12-14 Bom, 15-17 Muito bom, 18-19 Excepcional, 20 Elite), the hidden CA/PA, coaching licence, preferred formations (in/out of possession), job ratings and current job.
- For players, `--nation TEXT` keeps only those whose nationality or continent contains TEXT (FM's Portuguese names: `europa`, `brasil`, `america do sul`...).
- With `--staff`, `--nation TEXT` keeps only staff with scouting knowledge 30+ of that nation (FM's own name, e.g. `brasil`) and shows it in column `Con`. Knowledge is 0-100; FM's words: 100 Completo, 80-99 Extraordinário, 60-79 Excepcional, 50-59 Abrangente, 30-49 Muito Bom, 10-29 Mediano, 1-9 Básico (bands inferred from in-game profiles). `--staff-name` lists each person's nations.
- `--shortlist NAME` exports the listed staff (`--top N`) as an FM27 **staff** shortlist (FM's own `.ssf` format, separate from player shortlists). In FM: Staff → Shortlist → Load.
- Chairpersons are left out (FM gives them placeholder attributes).

Staff offsets come from [barak14/fm-editor's FM27 memory layout](https://github.com/barak14/fm-editor/blob/main/docs/fm27/memory-layout.md) and Jackhamerp24's FM27 editor offsets, checked against in-game profiles.

## Claude (MCP server)

```
fm-tactic-scout --mcp
```

Runs an MCP server over stdio so you can ask Claude about your save in plain language ("cheap young centre-backs for my Pioneer tactic", "which scouts know Brazil?"). Register it with Claude Code from the project folder:

```
claude mcp add fm-scout -- C:\path\to\fm-tactic-scout\target\release\fm-tactic-scout.exe --mcp
```

Tools: `list_tactics`, `rank_players` (all CLI filters, `future`, `shortlist`), `player`, `rank_staff` (`job`, `nation`, `shortlist`…), `staff`. Each call runs the CLI and returns its output, reading FM27's memory live. Start it from the project folder so the future score finds `snapshots\growth.tsv`. While it runs the `.exe` is locked, so stop it (or restart Claude) before rebuilding.

## Career history, PCA and future score

The game shows potential (PA), but not how much of it a player will actually reach, or whether he will grow into *your* role. This feature measures both from your own career.

### 1. Take snapshots

Load an older save of the **same career** in FM27 (club changes don't matter, the player IDs stay the same) and run:

```
fm-tactic-scout --snapshot snapshots\2032.tsv
```

This saves every player (CA, PA, age, club, value, 54 attributes) to a TSV file. Then load your current save and snapshot it too. The more years between snapshots, the better; several (e.g. 2032, 2035, 2038) work well.

### 2. Compare

With the current save loaded:

```
fm-tactic-scout --compare snapshots\2032.tsv --max-age 19 --min-pa 160
```

For players who were young back then, it reports:

- **reach**: CA now ÷ PA then (1.00 = reached the potential).
- **closed**: share of the CA→PA gap closed since; growth regardless of head start.
- Results by PA band, by age, by CA→PA gap, and moved club vs stayed.
- Correlation of each attribute back then with growth.
- Who grew the most and the biggest flops.
- **Attribute growth by position** (GK, DC, FB, DM, MC, W, AMC, ST): how many points each attribute gains per +10 CA. It's saved to `snapshots\growth.tsv`.

### 3. Use the projections

- **PCA (projected current ability):** expected CA in about 4 years, based on age, CA→PA gap, current CA, Determination and the hidden Professionalism and Ambition. Players over 21 keep their CA.
- **Future score:** the player's attributes are grown by his position group's typical growth up to his PCA (capped at 20), then scored against the slot's role. A high-PA player whose growth goes into attributes the role doesn't need ranks lower than his PA suggests.

Shown as `PCA` and `Fut` in the CLI and as *PCA* and *Future* in the UI. Rank by it with `--future` or the UI toggle. The future score needs `snapshots\growth.tsv`, so run the tool from the project folder.

Limits: the PCA weights are fitted on one career, and the projection assumes average development. Minutes played and individual training are not read, so treat it as a ranking aid (mean error ~8 CA), not a promise.

Hidden personality (Professionalism, Ambition, Pressure… 1-20) is read for every player, shown by `--player` and saved in new snapshots. In this career, youngsters with Professionalism 15+ closed 55% of their CA→PA gap in 6 years, against 34% for 1-9.

## Files

| Path | Contents |
|---|---|
| `src/main.rs` | CLI, filters, ranking, PCA |
| `src/gui.rs`, `src/ui.html` | local HTTP server and browser UI |
| `src/mem.rs`, `src/fm.rs` | reading FM27's process memory |
| `src/tactic.rs` | `.fmf` tactic parser |
| `src/roles.rs`, `data/roles.csv` | role key attributes and scoring |
| `src/shortlist.rs` | FM27 shortlist writer |
| `src/history.rs` | snapshots, comparison, growth table, projection |
| `src/mcp.rs` | MCP server (stdio) for Claude |
| `src/staff.rs` | staff search by job and staff profile |
| `snapshots/` | your snapshots and growth table (git-ignored) |

## Tests

```
cargo test
```
