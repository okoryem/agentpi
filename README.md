# agentpi

A bare home screen for running coding agents on a Raspberry Pi. You type what you want, a real Claude Code agent does it, and it asks you before it changes files or runs commands.

The goal is an operating system designed for AI to control: one short list of commands that buttons, typing and (later) voice all use. Today it's an early prototype that runs on top of Raspberry Pi OS, not a bootable system.

## What works

- Start up to two Claude Code agents, each in its own project folder
- Answer their questions in a pop-up that shows the exact command
- Stop an agent and everything it started
- See, undo and restore the files an agent changed
- Say things your own way: a small built-in AI (Qwen3 0.6B) runs on the Pi and works out which command you meant
- Restyle the screen by typing ("make the glass darker") or by editing `screen.conf`

## Safety

Every command an agent runs, and the Git behind undo, stays inside a wall made with [bubblewrap](https://github.com/containers/bubblewrap):

- It sees its own project and read-only system programs. Your home folder, sign-ins and SSH keys aren't there.
- It has no internet unless the agent asks for it. Then it gets a separate network, made with [pasta](https://passt.top), that can't reach the port that approves requests.
- When it ends, everything it started ends too.
- If the wall can't start, commands don't run.

Known limits:

- **Claude Code itself runs outside the wall**, because it needs your sign-in and the internet. Its file tools are held to the project by `src/policy.rs` instead.
- The wall shares the Pi's Linux kernel, so a kernel bug could get through it. It isn't as strong as a separate machine.
- A command you allow online can send out anything in its project, and can reach other devices on your home network.
- Memory and disk use aren't limited yet, so a runaway command could slow or fill the Pi.
- Undo covers files inside the project only. It doesn't cover the contents of Git repositories an agent creates there.
- The screen listens on `127.0.0.1` and is reached through SSH. It has no login of its own, so any program or user on either computer can use it while it's connected. Don't expose the port to a network.

This is an early prototype and hasn't had an independent security review.

## The built-in AI

Common phrases are matched instantly. Anything else goes to Qwen3 0.6B, which can only pick from a fixed list of commands, and never runs one itself. If its pick would change something, the screen says what it's about to do and waits for you.

It's small, and it's wrong often. On a Pi 4 it picked the right command for 21 of 30 test requests, then 14 of 20 new ones, in about 2 to 4 seconds each. It isn't good at conversation, and it can't code. That's what the connected agent is for. It hasn't been trained on these commands yet.

It uses about 700 MB of memory and works without the internet. Everything else still works if you don't install it.

## Set it up

You need:

- A 64-bit Raspberry Pi with Raspberry Pi OS, `git`, and [Claude Code](https://code.claude.com/docs) installed at `~/.local/bin/claude` and signed in
- The wall tools: `sudo apt install bubblewrap passt` on the Pi
- SSH key access to the Pi
- Rust, installed with `rustup`, on your own computer

Then:

```sh
rustup target add aarch64-unknown-linux-musl
cp pi.conf.example pi.conf    # fill in your Pi's login and key
./deploy.sh
./install-ai.sh               # the built-in AI, about 420 MB
./open-screen.command
```

To keep it running when you're logged out, run `loginctl enable-linger` on the Pi. It has been tested on a Raspberry Pi 4 (4 GB) with Debian 13, deployed from a Mac.

## How it fits together

| File | Job |
|---|---|
| `src/main.rs` | The command list, saved state and local web server |
| `src/agent.rs` | Runs Claude Code and passes its questions to you |
| `src/policy.rs` | Decides what is allowed, refused or asked |
| `src/local.rs` | Asks the built-in AI which command you meant |
| `src/wall.rs` | The wall around everything an agent runs |
| `src/undo.rs` | Git snapshots, kept outside the project |
| `src/screen.html` | The whole screen |

On the Pi, projects live in `~/projects`, the look in `~/.config/agentos/screen.conf`, and state and undo history in `~/.local/share/agentos`.

Run the tests with `cargo test`. They cover path checks, permission levels, command quoting, naming and undo. The wall, the agent runner and the screen have only been tested by hand.

## Next

1. Use it safely from a phone
2. Support for more AI companies, installed by asking
3. Start straight into the screen on a monitor
4. First-time setup and an image you can flash
5. Voice, and training the built-in AI on these commands

## License

[MIT](LICENSE). See [THIRD_PARTY.md](THIRD_PARTY.md) for the work of others it uses. Not affiliated with Anthropic or Raspberry Pi.
