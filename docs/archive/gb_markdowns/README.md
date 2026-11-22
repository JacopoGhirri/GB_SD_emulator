# Archive: Game Boy / Game Boy Color project documents

These are the instruction and log files of the finished Game Boy / Game Boy Color emulator
(git tag `game_boy_emulator_released`, commit `5bc29e2`). They are kept unchanged except for a banner,
because they document *why* things were built the way they were and what went wrong along the way.

| File | What it is |
|---|---|
| [CLAUDE_gb.md](CLAUDE_gb.md) | The builder-agent rules of the Game Boy project |
| [PROGRESS_gb.md](PROGRESS_gb.md) | The full running log: gate evidence, decisions, bugs, owner reports |
| [phases/](phases/) | The ten phase files (00 bootstrap ... 09 cleanup) |

The live files are `CLAUDE.md`, `PROGRESS.md` and `docs/phases/gba-*.md`. The GBA plan distils the lessons
from this log into its "Lessons carried over" section (CLAUDE.md section 12); read that first, and come here
only when you need the full story behind one of them.
