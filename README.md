# ErrorObserver

ErrorObserver is a command-line tool for Ubuntu and Debian-based systems with two parts:

- **Error solver**: give it a Linux error message (or pipe a failing command's output into it) and it explains the problem and suggests a fix, or says plainly that it has no confident fix and links the most similar solved questions.
- **English to Bash**: describe a task in English and it suggests a Bash command, refusing dangerous ones.

Both parts answer only when they are confident, and every command is checked by a safety layer before it is shown.

## Usage

```bash
errorobserver "E: Unable to locate package htop"
sudo apt install htopp 2>&1 | errorobserver      # diagnose a command's output
errorobserver --bash "count the lines in notes.txt"
errorobserver --bash                              # interactive translation
errorobserver --help
```

Example:

```text
$ errorobserver "bash: htop: command not found"
Category: missing_file (99% confidence)

Diagnosis: htop is provided by the package htop.

Fix:
  $ sudo apt install htop   [caution: runs with administrator rights]

Review each command before running it.

Similar posts:
  https://unix.stackexchange.com/questions/307794 (100% similar)
  ...
```

Options:

| Option | Meaning |
|---|---|
| `--all` | Also show unverified fix suggestions taken from similar posts |
| `--json` | Print the diagnosis as JSON |
| `--bash "<request>"` | Translate one request; without a request, start an interactive session |
| `--exclude-post <url>` | Ignore one post (used for evaluation) |

The tool adapts to the system it runs on: on Debian and Raspbian it leaves out Ubuntu-only steps (enabling universe or multiverse), and on systems without apt it explains the cause without suggesting apt commands.

## How it decides

**Error solver**

1. A knowledge base of 43 rules recognises common errors (missing commands, packages, libraries, headers and Python modules, missing or expired repository keys, dpkg locks and interruptions, full `/boot`, end-of-life releases, missing locales, and more). Package names are looked up in the Ubuntu 24.04 package lists. A rule either gives a **fix** or, when the cause cannot be pinned down, a **hint** with checks to run.
2. A logistic regression classifier (TF-IDF features) assigns one of nine categories.
3. The error is matched against about 20,000 solved questions from Ask Ubuntu, Unix & Linux and Super User (TF-IDF, cosine similarity); the closest are linked. With `--all`, commands that several similar posts agree on are shown as unverified suggestions.

4. When it runs on the system where the error happened, it also runs read-only checks before answering: whether apt knows the package, when the package lists were last updated, which repositories are enabled, where a "missing" command actually is, whether a package manager is running, which locales are installed, and file owners and permissions. These turn many guesses into confirmed fixes. They read files and run only `apt-cache policy` and `locale -a`; nothing is changed. `--no-checks` turns them off.

**English to Bash**

A CodeT5+ (220M) model fine-tuned on NL2Bash, NL2SH-ALFA and the tldr pages generates 10 candidate commands. Before generating, it is given the manual: the five most likely commands (chosen by the training requests most like yours and by the man page summaries) and the man page paragraphs that match the request best, taken from Ubuntu 24.04's own man pages (`data/manual.jsonl.gz`, built by `build_manual.py`). Candidates that do not parse as Bash or use unknown programs are removed. The model's own score for the best remaining candidate decides how it is shown: **Command** (confident), **Possible command** (low confidence, with similar examples), or only similar examples from the training data. Without Python or the model, it falls back to the examples.

**Safety**

Every command is checked against rules: destructive commands (for example deleting system folders or overwriting disks) are hidden, and risky ones (administrator rights, deleting files) carry a caution label. Nothing is ever run automatically.

## Accuracy

Measured on data the tool was not built or tuned on, with every answer checked by hand ("useful" means the answer points to the right cause or a step that is part of the fix).

| Part | Test data | Answers | Correct when answering |
|---|---|---|---|
| Error solver | 2,460 held-out errors (Ask Ubuntu, Unix & Linux, Super User) | 6.7% | 74% solve or useful (41% solve) |
| Error solver | 3,822 fresh errors (Server Fault, Raspberry Pi) | 3.5% | 66% ±8% solve or useful; 78% for questions about Ubuntu |
| English to Bash | 281 NL2SH-ALFA test requests, "Command" level | about 19% | about 75% of commands work (cut-off chosen on one half, tested on the other) |
| English to Bash | 281 NL2SH-ALFA test requests, always answering | 100% | 53% ±6% of first commands work (previous CodeT5-base model: 47%) |

Many of the fresh errors came from systems without apt (CentOS, RHEL, macOS) or from old Debian and Raspbian releases. When the tool runs on such a system it reads `/etc/os-release` and no longer presents apt fixes as fixes; that check could not be simulated in the test. The rules were refined after the fresh test, so its numbers describe the version before those changes.

**Reproduced errors (system checks on).** From a blind random sample of 200 real errors, 80 were common software errors (package management, missing commands and libraries, permissions, sudo, scripts, locale and hostname). 35 of those could be reproduced with the same cause on Ubuntu 24.04; each was triggered for real, and a fix counted only if running it made the original command succeed.

| | Result |
|---|---|
| Reproduced in-scope errors answered correctly | 13 of 35 (37%) |
| Confident fixes that worked | 12 of 15 (80%) |

The tool is deliberately cautious: for most inputs it gives no confident answer and links similar questions instead.

## Installing a release (Linux)

```bash
tar xzf errorobserver-0.1.0-linux-x86_64.tar.gz
cd errorobserver-0.1.0-linux-x86_64
./install.sh --user        # or: sudo ./install.sh  (installs into /usr/local)
```

For `--bash` with the model, the release must include it (`package.sh --with-model`), and the Python packages are needed once:

```bash
python3 -m pip install --user -r ~/.local/share/errorobserver/requirements-bash.txt
```

The data folder is found automatically next to the program (`../share/errorobserver`). Set `ERROROBSERVER_HOME` to use another folder and `ERROROBSERVER_PYTHON` to use another Python.

## Building from source

Requirements: Rust (2024 edition), Python 3.11+ with the packages below.

```bash
python -m venv .venv && source .venv/bin/activate     # Windows: .venv\Scripts\Activate.ps1
pip install pandas scikit-learn beautifulsoup4 bashlex huggingface-hub pyarrow
pip install torch "transformers<5"                     # only for the Bash model

python load_data.py 5 extra       # download and extract errors (output/errors.csv)
python clean_errors.py            # remove non-errors and answers that belong to other questions
python train_classifier.py        # models/classifier.json
python prepare_nl2bash.py extra tldr man   # output/nl2bash.csv
python train_bash_model.py train       # models/bash_model (needs a GPU)

cd core && cargo build --release && cargo test --release
```

`train_bash_model.py train --no-manual --model Salesforce/codet5-base` trains the previous setup for comparison. By default the translator only suggests common commands (`data/common_commands.txt`, built on Ubuntu by `build_common.py`, plus programs used 3+ times in NL2Bash and NL2SH-ALFA); `--all-commands` allows any Ubuntu command. `data/manual.jsonl.gz` is rebuilt on Ubuntu with `python3 build_manual.py <folder with man1/ man6/ man8/>`.

Evaluation helpers: `train_bash_model.py evaluate --test alfa` (also `--test nl2bash`, `--test tldr`), `train_bash_model.py score`, `tune_bash_confidence.py`, `load_fresh.py`.

To build a Linux release: `./package.sh` (add `--with-model` to include the 850 MB Bash model).

## Limitations

- Package names are checked against Ubuntu 24.04; on other releases a few names differ, and the tool says so when it can read `/etc/os-release`.
- About a quarter of the questions in the source dataset come with an answer from a different question; those answers are detected and ignored, but some may remain.
- The Bash model was trained on short, single-line tasks and is weak on long or unusual requests.

## Data and licences

Questions and answers come from the Stack Exchange network (Ask Ubuntu, Unix & Linux, Super User) through the HuggingFaceH4/stack-exchange-preferences dataset, licensed CC BY-SA 4.0; the tool links every post it uses. English-to-Bash data: NL2Bash (Lin et al., 2018), NL2SH-ALFA and the tldr pages (tldr-pages contributors, CC BY 4.0). The manual paragraphs come from the man pages in Ubuntu 24.04 packages; each page keeps its own licence. The method of giving the model documentation follows DocPrompting (Zhou et al., 2023). Package lists: Ubuntu 24.04 archive indexes.
