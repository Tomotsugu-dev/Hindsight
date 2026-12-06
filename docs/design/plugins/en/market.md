# Plugin market

Overview: [Plugin backend architecture](plugins-architecture.md).

**This doc designs**: where plugins come from. It covers four things:

- how plugin authors publish a plugin;
- where Backglance finds plugins and downloads them;
- how to make sure downloaded files were not changed, and that plugin ids are unique;
- where the download counts come from, and how the market page sorts and filters plugins.

**Publishing**

```mermaid
flowchart LR
  A["Plugin author"] -->|"releases,<br/>uploads the zip"| REL[("Author's repo<br/>Releases")]
  A -->|"opens a PR<br/>adding a record"| IDX[("Official repo<br/>plugins.json")]
  O["Backglance maintainer"] -->|"reviews and<br/>merges the PR"| IDX
```

**Installing**

```mermaid
sequenceDiagram
  participant H as Backglance<br/>market page
  participant I as Official repo main<br/>plugins.json
  participant S as Official repo stats<br/>downloads.json
  participant R as Author's repo<br/>Releases
  Note over H: The user opens<br/>the market page
  par At the same time
    H->>I: Reads the list
  and
    H->>S: Reads the<br/>download counts
  end
  Note over H: The user clicks<br/>Install
  H->>R: Downloads the zip<br/>from the URL in the list
```

- The official repo holds only the list file `plugins.json` and the plugin icons `icons/<id>.png`. It holds no plugin code. The zip lives in the Releases of the author's own repo.
- The market page reads icons from the official repo, not from the authors' servers. Otherwise, opening the market page would send a request to every author's server. After install, the plugin uses `icon.png` from its package. PR review checks that the two are the same image.
- The official repo is separate from the main Backglance repo. Publishing PRs do not mix with app code and do not run the main repo's CI.
- PR review keeps plugin ids unique.
- The market page reads the list once when the user opens it. It does not fetch the list in the background on a timer.
- If the list cannot be read (no network, a 10-second timeout, or a format it does not know), the "Downloadable" column shows the reason. The "Installed" and local zip columns are shown as usual.

### List file format

The outer level is the format version. `plugins` has one record per plugin, and `versions` has one record per version:

```json
{
  "format_version": 2,
  "plugins": [
    {
      "id": "hindsight-focus",
      "name": "Focus",
      "author": "someone",
      "description": {
        "zh-CN": "离今天的目标还差多少，切到娱乐时提醒",
        "en": "How far you are from today's goal. Reminds you when you switch to entertainment."
      },
      "repo": "someone/hindsight-focus",
      "versions": [
        {
          "version": "0.2.0",
          "url": "https://github.com/someone/hindsight-focus/releases/download/0.2.0/hindsight-focus-0.2.0.zip",
          "sha256": "…",
          "permissions": ["stats.read", "stats.today", "focus.changed", "focus.category", "notifications"],
          "storage_mb": 10
        },
        {
          "version": "0.1.0",
          "url": "https://github.com/someone/hindsight-focus/releases/download/0.1.0/hindsight-focus-0.1.0.zip",
          "sha256": "…",
          "permissions": ["stats.read", "stats.today", "focus.changed", "focus.category"]
        }
      ]
    }
  ]
}
```

- `format_version` is the version of this file's structure. Backglance reads it first. If it does not know the version, it reports an error and does not parse the plugins.
- If the entry of one plugin cannot be parsed (a field is missing or has the wrong type), Backglance skips that plugin and still shows the others. Backglance 0.10.2 and older report an error for the whole file and cannot open the market, so check the format of a PR before it is merged.
- `description` holds the description in each language. The keys are the language codes of the interface: `zh-CN`, `zh-TW`, `en`, `ja`, `pt-BR` and `es`. The market page shows the interface language. Without it, it shows `en`; without `en`, the first language by code.
- When a plugin with the same `id` has a new version, the author opens a PR that adds a record to `versions`. Old versions can be kept.
- Each version has its own `permissions` and `storage_mb`, because different versions may ask for different ones. `storage_mb` is the disk space, in MB, that the plugin asks for its own database. A plugin that uses no database leaves it out, like 0.1.0 above. The market page shows the permissions and disk space of that version before the download. What the user approved is passed to the install and stored in the plugins table (see [① Installing plugins](install.md)).

### Download counts

backglance-plugins counts the downloads of each plugin once a day and writes them to `downloads.json` in its `stats` branch. How it counts them is in [count_downloads.py](https://github.com/Tomotsugu-dev/backglance-plugins/blob/main/scripts/count_downloads.py) in that repo.

```json
{
  "format_version": 1,
  "downloads": {
    "hindsight-focus": 10,
    "hindsight-reminder": 6
  }
}
```

- Backglance does not ask the GitHub API itself: requests without a login get only 60 per hour per IP.
- If Backglance cannot read this file, the market still opens. It shows no download counts and keeps the order of plugins.json.

## The three columns of the market page

| Column | What it shows | Where the data comes from |
|---|---|---|
| Installed | Installed plugins. When there is a newer version, it shows "Update to x", and the menu next to it can pick any online version | The plugins table, plus the online versions, description and download count with the same id |
| Downloadable | Online plugins that are not installed, sorted by download count from most to fewest | plugins.json and downloads.json |
| Local zips | Packages in `plugin-zips/` (see [① Installing plugins](install.md)) | The folder |

- "Downloadable" is split by id: an installed plugin is not in the "Downloadable" column, whether or not there is a newer version online.
- If an installed plugin can be updated, the update shows in "Installed".
- Sorting: plugins with more downloads come first. Plugins with the same count, or with no count, keep the order of plugins.json.
- Filter: "Most downloaded" shows every plugin and is the default. "Official" shows only official plugins.
- Search: looks in the name, author, repository name and the description in the interface language. It ignores case and runs only on this computer.
- Cards and installed plugins have one more line: the download count and a link to the repository. The link shows only the repository name, because the author is shown above it. A plugin that is not in the online list shows neither this line nor a description.
