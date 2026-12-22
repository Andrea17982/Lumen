<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/title-dark.svg">
    <img src="docs/readme/title.svg" width="880" alt="Lumen">
  </picture>
  <p><a href="https://github.com/Andrea17982/Lumen/releases/latest">Download beta</a> · <a href="https://andrea17982.github.io/Lumen/">Website</a> · <a href="docs/README.md">Docs</a> · <a href="README.it.md">Italiano</a></p>
</div>

Open a project in **Lumen** and work with Claude Code, Codex or a local Ollama model in the same window. Pick an agent yourself or let Auto choose one and switch when you hit a usage limit.

<p align="center">
  <a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc"><img src="docs/images/demo-video.jpg" width="880" alt="Play the Lumen demo on YouTube"></a>
</p>

[Watch the 90-second demo](https://www.youtube.com/watch?v=Wvwkt5OkNfc) · [Build from source](docs/development.md) · [Known limits](docs/validation.md)

## Try it on a project

Install the CLI you already use, sign in and open a repository. Start in **Read only** with a question you can check against the code.

> Where does the app save my settings? Show me the file that writes them and the test that covers it.

When you’re ready to edit, switch to **Ask first**. Put recurring instructions such as your test command in `LUMEN.md` so they follow the project across conversations.

For larger changes, **Best quality** lets Auto split work across agents. [Orchestra](docs/product.md) gives each worker a separate Git worktree, then brings the changes together and runs checks.

## Before installing

The public beta supports Windows x64, Apple silicon and Linux x64. Back up your Lumen data before updating. Autopilot gives agents broad access to your computer. Read the [security notes](SECURITY.md) before enabling it.

The [MIT core](LICENSE) is free. Pro is visible in the beta and isn’t on sale yet. I use Claude Code and Codex to write the app and its tests.

[Credits](THIRD_PARTY_NOTICES.md) · [T3 Code adaptations](src-tauri/resources/legal/t3code/ADAPTATIONS.md) · [Privacy](docs/legal/privacy.md)
