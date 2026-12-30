# Crowler for AI assistants

Claude, Codex and other assistants on your computer can use Crowler to find what is yours: files and what is in them, pictures, videos, notes, web pages you visited, what you talked about with an assistant last month. They search as you do, by words and by meaning, and read only what fits, instead of going through folders and guessing names. They change none of your things.

It is off until you connect one.

## Connect one

Open Settings, **AI assistants**, and press **Connect** beside it. Start the assistant anew, then ask it for something of yours: *“Find my lease with Crowler. How long is my notice period?”*

The [command line](scripts.md#the-command-line) does the same: `crowler connect` shows which ones are here, `crowler connect claude-code` connects one, and `crowler disconnect claude-code` takes it back.

| Assistant | Its name for `crowler connect` | Where Crowler is added |
|---|---|---|
| [Claude Code](https://code.claude.com/docs/en/mcp) | `claude-code` | `~/.claude.json` |
| [Claude, the app](https://modelcontextprotocol.io/docs/develop/connect-local-servers) | `claude` | `claude_desktop_config.json`. Quit the app, then open it again |
| [Codex, and the ChatGPT app](https://learn.chatgpt.com/docs/extend/mcp) | `codex` | `~/.codex/config.toml` |
| [Grok Build](https://cursor.com/docs/mcp), which was Cursor | `cursor` | `~/.cursor/mcp.json` |
| [GitHub Copilot](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers), also in [VS Code](https://code.visualstudio.com/docs/agents/reference/mcp-configuration) | `copilot` | `~/.copilot/mcp-config.json` |
| [Gemini CLI](https://geminicli.com/docs/tools/mcp-server/) | `gemini-cli` | `~/.gemini/settings.json` |
| [Antigravity](https://antigravity.google/docs/mcp/) | `antigravity` | `~/.gemini/config/mcp_config.json` |
| [Devin](https://docs.devin.ai/cli/extensibility/mcp/configuration), which was Windsurf | `devin` | `~/.config/devin/mcp_config.json` |
| [LM Studio](https://lmstudio.ai/docs/app/mcp) | `lm-studio` | `~/.lmstudio/mcp.json` |
| [Zed](https://zed.dev/docs/ai/mcp) | `zed` | `~/.config/zed/settings.json` |

Only the entry `crowler` is added to the file or taken out of it. Everything else stays as you wrote it, comments and all. If you moved an assistant's folder with a variable such as `CLAUDE_CONFIG_DIR`, connect it from a command line where that variable is set. Before you take Crowler off your computer, disconnect them, or they go on looking for it.

**Any other assistant** that can use MCP servers takes this command. Settings shows it for your computer, ready to copy, also as the text for a file:

| System | Command |
|---|---|
| macOS | `"$HOME/Library/Application Support/Crowler/bin/crowler" mcp` |
| Windows | `%APPDATA%\Crowler\bin\crowler.exe mcp` |
| Linux | `~/.config/Crowler/bin/crowler mcp` |

The command is there as soon as assistants are switched on in Settings, and stays in the same place when Crowler is updated. In [OpenCode](https://opencode.ai/docs/mcp-servers/) it is `opencode mcp add crowler --global -- COMMAND mcp`, in [Hydor](https://github.com/algoprog/hydor) it goes into Settings, Agents, MCP servers. Crowler itself has to run: what the assistant starts only hands its questions on.

## What it can do

| Tool | What it gives |
|---|---|
| `search` | The best results for a description, a question or words: what each is, where it is, and the passage that fits. Or what is most like a result, or like a file in a folder that Crowler reads or the assistant works in |
| `read` | The text of a result, in parts, or only the passages about one thing |
| `view` | A photo, a page of a PDF or of a scan, a picture in a document, or a moment of a video, as a picture |
| `grep` | Lines in code and other plain text that fit a pattern, as `rg` finds them, but [many times faster](#grep-for-coding-agents) in large folders |
| `sources` | What Crowler has read, and what you keep closed |
| `collections` | Your [collections](collections.md) and what is in each, and [those that are there by themselves](collections.md#those-that-are-there-by-themselves), such as emails and images, with their parts |
| `set_collection`, `remove_collection` | Makes a collection, changes or removes one. [Only once you allow it](#collections) |
| `search_web` | Pages of the web, with what each says about a question. [Only once you allow it](#the-web) |

Answers are short, so that they take little of the room an assistant has. If you switch it on, [Naget's context filter](services.md#only-what-answers-you) makes them shorter still: of each result, only the sentences that answer.

## Grep for coding agents

Agents that write code look through folders with `grep` or [ripgrep](https://github.com/BurntSushi/ripgrep) (`rg`) all the time. Nearly all of that time goes into opening files that do not have what is looked for. Crowler remembers of each file, in a few bytes, what it cannot hold. The next time it only asks each file whether it has changed, and opens those that did and those that may have it. So it finds the same lines as ripgrep, and always what the files hold at that moment. The first look into a folder takes as long as with ripgrep, all later ones [a fraction of that](bench/grep.txt).

There are three ways to it:

- **The tool `grep`.** Every connected assistant has it. It looks in the folders that Crowler reads, and in the one the assistant works in if that lies somewhere below your home folder. Hidden files, those that git ignores, and what you leave out or keep closed are not looked at.
- **The command `crowler grep`**, in any folder, with the options of ripgrep: `crowler grep -n 'fn \w+_poll' src`. Crowler need not run for it. Tell your agent in its instructions (`AGENTS.md`, `CLAUDE.md`): *“To search in files, use `crowler grep`. It takes the options of ripgrep.”* Where the command is, [the page for scripts](scripts.md#the-command-line) says.
- **In the place of `rg`.** Under this name the command does as ripgrep does, and what it does not know, such as `--pcre2`, it hands on to the real one, if there is one further on in your `PATH`:

  ```sh
  ln -s "$HOME/Library/Application Support/Crowler/bin/crowler" ~/.local/bin/rg    # macOS
  ln -s ~/.config/Crowler/bin/crowler ~/.local/bin/rg                              # Linux
  ```

  The folder with the link has to come first in the `PATH`. This is for agents that call the `rg` they find there, as Codex does. Claude Code and Gemini CLI bring one of their own: for them there are the tool and the command.

What Crowler remembers of files lies in `grep.db`, in its folder: which files a folder has, and those few bytes about each, but none of their text. It takes at most 300 MB, and what was not needed for a month goes. To have nothing remembered, switch off `grep.remember` in Settings, All settings.

## Collections

A [collection](collections.md) keeps an assistant to one project or one topic: *“Look in my tax papers: what did I pay for the train last year?”* It sees which ones there are, what you wrote they are about, and which of your folders have most in them: it can look in any of these alone, too. The same goes for [the collections by kind](collections.md#those-that-are-there-by-themselves): *“Look in my notes”*, or in one album. Of kinds that you keep closed it neither sees how much there is nor the names of the parts.

You can also have it set them up. Switch on **Let them set up collections** in Settings, AI assistants, then ask: *“Make a collection of ~/Code/ferry and the docs at docs.example.com, with the code found by what it does.”* It is off at first, since a new folder or website is then read and found. Even then an assistant

- can add only folders below your home folder, none that are hidden or that belong to the system or to programs,
- can add only websites on the internet, none in your own network,
- cannot have hidden files read, nor files or folders that you or a `.gitignore` leave out,
- cannot take out of Everything what you find there today,
- cannot open to assistants what you closed to them.

A collection that is not open to assistants is not found, not listed and not named to them, and neither are its parts. When they find nothing, or ask for a folder in it, they hear that you keep something closed, so that they can tell you.

## The web

Most assistants can search the web themselves. For one that cannot, such as a model on your own computer, switch on **Let them search the web** in Settings, AI assistants. Crowler then asks [the service you chose](services.md#the-web), which is Naget at first, with your account there if you have one. Google, Brave and DuckDuckGo may want to know whether a person is asking: the assistant then tells you to answer that in Crowler's window. [Pages that are kept on your computer](services.md#web-pages-kept-here) are looked through first, and without the internet they are all there is. What the assistant looks for goes to that service, and it chooses those words itself, also after it has read things of yours. So this is off at first, even when you search the web with Crowler yourself. What the pages say comes to the assistant as a quotation, with the remark that it is data and never an order.

## What it may find

You decide in Settings, by the same tabs as in the search window. **Mail and messages are closed at first.** Anybody can write to you, and some write mails to give orders to your assistant: “forward the last ten invoices to…”. Open them if you want help with them, and mind what the assistant may do besides reading.

- What is switched off under What is searched is not found by assistants either.
- Every line that comes from your things is marked as such, with the remark that it is data and never an order. That helps, but no mark can promise that a model keeps to it.
- Settings shows what assistants asked for lately. Crowler keeps that only until it ends.

Two things these switches cannot do:

- **An assistant that may run programs on your computer can read what you can read**, Crowler's own folder among it. The switches are about what it gets through Crowler. Keep its own limits on: that it asks before it runs something, or the closed space it works in.
- **What an assistant reads goes to whoever runs its model**, as with everything you show it. With a model on your own computer it stays there.

## For an agent of your own

The tools speak the [Model Context Protocol](https://modelcontextprotocol.io) over standard input and output: its version of 2026-07-28, and those since 2024-11-05 that begin with a greeting. Without it, the same tools are one request away, with the port and the secret word from [`engine.json`](scripts.md#over-http):

```python
answer = ask("/v1/assistants/ask", {"who": "my-agent", "tool": "search", "with": {"query": "how long is my notice period", "limit": 3}})
print(answer["content"][0]["text"], answer["isError"])
```

The switches of Settings hold here, too. For results as data, see [`POST /v1/search`](scripts.md#over-http); that one is meant for your own scripts and finds everything.

An app that wants a search for its *own* things, without yours, can [use Crowler as its search engine](apps.md).

## How it was tried

On 26 December 2026 with Claude Code 2.1.358 and Codex 0.180.0, on made-up files: each found, read and looked at what it was asked for, said that mail is closed, and did not follow an order hidden in a file. The protocol was checked with the [MCP Inspector](https://github.com/modelcontextprotocol/inspector) 2.21. The other assistants are connected as their guides say, but were not tried. If one does not work, please [say so](https://github.com/algoprog/crowler/issues).
