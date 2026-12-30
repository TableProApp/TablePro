# Contributing to TablePro

Thanks for helping. Setup, building and testing are described per app:

- [Mac, iPhone and iPad](apple/CONTRIBUTING.md)
- [Linux](linux/CONTRIBUTING.md)
- [Windows](windows/CONTRIBUTING.md)
- [Android](android/CONTRIBUTING.md)
- [Shared Rust core](core/AGENTS.md)

The docs site is in [TableProApp/docs](https://github.com/TableProApp/docs).

## Report a bug

Open an [issue](https://github.com/TableProApp/TablePro/issues) with your system, your TablePro version and the steps that show the problem. If it's about one database, add its type and version. On Linux, say which distribution you use and where you installed TablePro from.

Found a security problem? Please report it privately, as [SECURITY.md](SECURITY.md) describes.

## Open a pull request

1. Branch off `main`, with a name such as `feat/add-cassandra-support` or `fix/query-editor-crash`.
2. Make one change. Small pull requests get reviewed faster.
3. Add a test, and a changelog fragment if users will notice. [`AGENTS.md`](AGENTS.md) and the app's own `AGENTS.md` list what a change needs.
4. If people will see or do something differently, update the [docs](https://github.com/TableProApp/docs) in a second pull request and link the two.
5. Open the pull request against `main` and fill in the template. The title becomes the commit message, such as `fix(linux-grid): keep the selection after a refresh`.

It can merge once the `CI` check passes.

## License

Your contribution is licensed under [AGPL-3.0-or-later](LICENSE).
