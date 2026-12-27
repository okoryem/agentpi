# agentpi

A bare home screen for running coding agents on a Raspberry Pi. You type what you want, a real Claude Code agent does it, and it asks you before it changes files or runs commands.

The goal is an operating system designed for AI to control: one short list of commands that buttons, typing and (later) voice all use. Today it's an early prototype that runs on top of Raspberry Pi OS, not a bootable system.

## What works

- Start up to two Claude Code agents, each in its own project folder
- Answer their questions in a pop-up that shows the exact command
- Stop an agent and everything it started
- See, undo and restore the files an agent changed
- Restyle the screen by typing ("make the glass darker") or by editing `screen.conf`

## Safety: read this first

**Agents are not sandboxed yet.** Don't use this on a machine that holds anything sensitive.

- The file tools are limited to the agent's project. **A shell command you allow is not.** It runs as your user, so it can read or change anything you can, including your Claude sign-in.
- An allowed command can also reach the local control port, so it could approve its own later requests.
- Undo covers files inside the project only.
- The screen listens on `127.0.0.1` and is reached through SSH. It has no login of its own, so any program or user on either computer can use it while it's connected. Don't expose the port to a network.

## Set it up

You need:

- A 64-bit Raspberry Pi with Raspberry Pi OS, `git`, and [Claude Code](https://code.claude.com/docs) installed at `~/.local/bin/claude` and signed in
- SSH key access to the Pi
- Rust, installed with `rustup`, on your own computer

Then:

```sh
rustup target add aarch64-unknown-linux-musl
cp pi.conf.example pi.conf    # fill in your Pi's login and key
./deploy.sh
./open-screen.command
```

To keep it running when you're logged out, run `loginctl enable-linger` on the Pi. It has been tested on a Raspberry Pi 4 (4 GB) with Debian 13, deployed from a Mac.

## How it fits together

| File | Job |
|---|---|
| `src/main.rs` | The command list, saved state and local web server |
| `src/agent.rs` | Runs Claude Code and passes its questions to you |
| `src/policy.rs` | Decides what is allowed, refused or asked |
| `src/undo.rs` | Git snapshots, kept outside the project |
| `src/screen.html` | The whole screen |

On the Pi, projects live in `~/projects`, the look in `~/.config/agentos/screen.conf`, and state and undo history in `~/.local/share/agentos`.

Run the tests with `cargo test`. They cover path checks, permission levels, naming and undo. The agent runner and the screen have only been tested by hand.

## Next

1. Sandbox each agent, and keep the control port out of its reach
2. Start straight into the screen on a monitor
3. Voice
4. An image you can flash

## License

[MIT](LICENSE). Not affiliated with Anthropic or Raspberry Pi.
