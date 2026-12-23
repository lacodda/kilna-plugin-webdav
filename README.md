<p align="center">
  <a href="https://github.com/lacodda/kilna-plugin-webdav/actions"><img src="https://img.shields.io/github/actions/workflow/status/lacodda/kilna-plugin-webdav/ci.yml?style=flat-square" alt="CI"></a>
  <a href="https://github.com/lacodda/kilna-plugin-webdav/releases"><img src="https://img.shields.io/github/v/release/lacodda/kilna-plugin-webdav?style=flat-square" alt="Release"></a>
  <a href="https://github.com/lacodda/kilna-plugin-webdav/blob/main/LICENSE"><img src="https://img.shields.io/github/license/lacodda/kilna-plugin-webdav?style=flat-square" alt="License"></a>
</p>

> Keeps a [kilna](https://github.com/lacodda/kilna) space's files on any WebDAV server: Nextcloud, ownCloud, Yandex Disk, a NAS, or a server of your own.

kilna can keep a space's files in a cloud as well as on the disk, and free the disk of the ones you no longer work on. It talks to the cloud through a storage plugin. This one speaks WebDAV itself: nothing else has to be installed.

## Install

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/lacodda/kilna-plugin-webdav/main/tools/install.ps1 | iex
```

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/lacodda/kilna-plugin-webdav/main/tools/install.sh | sh
```

The installer puts the plugin in kilna's `plugins` folder. `KILNA_PLUGIN_WEBDAV_VERSION` pins a release, `KILNA_PLUGIN_WEBDAV_DIR` another folder. It needs kilna v0.257 or later, and v1.25 to tidy the folders a move leaves empty.

## Using it

1. In your service's settings, make an **app password** for kilna. Nextcloud: *Settings → Security → Devices & sessions*. Yandex: *Yandex ID → Security → App passwords → Files (WebDAV)*. The account's own password often does not work, and need not be given away.
2. In kilna: **Settings → Plugins → WebDAV**. Fill in the address, the user name and that password.
3. **Settings → Files → Cloud**: choose **WebDAV** as the storage plugin and a folder, such as `/kilna/My space`, and save the profile.

A file goes to the same place under that folder as it has under the space's media folder, so the cloud reads like the disk without kilna.

## Settings

| Key | Default | Meaning |
| --- | --- | --- |
| `address` | empty | The WebDAV address the service gives. Asked over https unless it begins with `http://`. |
| `user` | empty | The user name. |
| `password` | empty | The app password. kilna keeps it on this machine only, outside the space and its backups. |

| Service | Address |
| --- | --- |
| Nextcloud | `cloud.example/remote.php/dav/files/<user name>`, as *Files → Files settings → WebDAV* shows it |
| Yandex Disk | `webdav.yandex.ru` |
| A NAS or a server of your own | `http://192.168.1.10:5005/files` - over plain http the password can be read on the way |

The password goes as Basic sign-in, the kind every service above takes. A server that asks for Digest only is not supported.

## What it does with the server

| kilna asks | The plugin does |
| --- | --- |
| `put` | `MKCOL` the folders that are missing, `PUT` the file under a name of its own - `.{name}.kilna` - asks for its size, and only then `MOVE`s it into place; a file already there is never written over |
| `get` | `GET` the file to `.{name}.webdav` beside its place - a name kilna never lists - and moves it into place whole; a dropped connection goes on from where it dropped, or begins again when the server gives no parts |
| `list` | `PROPFIND` folder by folder: many servers give one level at a time |
| `stat` | `PROPFIND` the one path |
| `remove` | `DELETE` the file, into the service's bin when it keeps one; a folder is refused, since that would take everything in it |
| `cancel` | deletes what a stopped transfer left |
| `move` | `MOVE` on the server - no byte comes down; never onto another file |
| `prune` | `DELETE` a folder a move left empty, asked what it holds just before |

A call the server was too busy for, or that got no answer, is made again up to five times, a little later each time. A file whose answer was lost is asked about, not sent again.

A file goes in one request, so what sits in front of a server may limit its size - a proxy, or PHP's own settings for uploads. The plugin says so when it is told.

## Status

Checked with every push against WsgiDAV and Apache's `mod_dav` on Linux, and against WsgiDAV on Windows: names in any script, a file of 40 MB, a move, empty folders, a wrong password. Nextcloud, ownCloud and Yandex Disk have not been tried with accounts of theirs; if one answers otherwise, an issue with its words helps.

To run the same checks against a server of your own, see `tests/live.rs`.

## The protocol

A kilna plugin is an executable run once per call: `--manifest` prints what it offers, `run` reads one invocation on stdin and prints one outcome on stdout. A storage plugin names its service in the manifest and answers `put`, `get`, `list`, `stat`, `remove` and `cancel` with `"target": "storage"`; this one offers `move` and `prune` beyond them. See [Writing a plugin](https://lacodda.github.io/kilna/guides/writing-a-plugin/).

## License

MIT
