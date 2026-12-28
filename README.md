# agentpi

A bare home screen for running coding agents on a Raspberry Pi. You type what you want, a real Claude Code agent does it, and it asks you before it changes files or runs commands.

The goal is an operating system designed for AI to control: one short list of commands that buttons, typing and (later) voice all use. Today it's an early prototype you install on top of Raspberry Pi OS. There's no image to flash yet.

## What works

- Start up to two Claude Code agents, each in its own project folder
- Answer their questions in a pop-up that shows the exact command
- Name your agents and pick an AI for each ("Bob, build a tip calculator"). Only Claude works today; OpenAI, Google and Grok can be chosen but aren't connected yet
- Leave the mic on: it acts when you pause, and "never mind" takes it back. There's no wake word, so it reacts to requests from anyone nearby.
- Say yes once and an agent can change files and run offline commands in its project until that job ends. You can say it out loud. Internet access is asked about each time, and needs a click
- Choose who you talk to: the small built-in AI, or Claude ("switch the main model to Claude"). Claude remembers the conversation and picks from a fixed list of commands. What you say is then sent to Anthropic, including anything an always-on mic picks up
- Stop an agent and everything it started
- See, undo and restore the files an agent changed
- Say things your own way: a small built-in AI (Qwen3 0.6B) runs on the Pi and works out which command you meant
- Start straight into the screen on a monitor, and restart or shut down by asking
- Choose a Wi-Fi network from the screen, going back to the old one if it fails
- Talk instead of typing, with speech recognition that runs on the Pi, and hear short replies
- Control volume and mute, and connect Bluetooth speakers, headphones, keyboards and mice
- Look through your projects, add and download files, and get things back from the trash
- Share it: each person has their own projects, agents, history and look, with a password of any length or none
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
- The screen listens on `127.0.0.1` and is reached through SSH. Don't expose the port to a network.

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

For voice, run `./install-voice.sh`. It downloads about 100 MB and builds whisper.cpp on the Pi, which takes several minutes. Recordings go from your browser to the Pi, are never saved, and go nowhere else. What you say is only put in the type bar: you press Go, and risky actions still ask. Spoken replies use your browser's own voices.

For sound and Bluetooth, run `./install-sound.sh`. It asks for your Pi password and installs PipeWire. The Pi stays hidden from other Bluetooth devices, and only accepts new ones while you're pairing. Keyboards that need a code typed to pair don't work yet.

To use it on a monitor, run `./install-screen.sh` too. It asks for your Pi password, then:

- installs a full-screen display program and a Chromium that can only open this screen
- opens the screen on any monitor connected to the Pi, now and at every start
- hides most startup text, keeping copies of `cmdline.txt` and `config.txt` ending in `.before-agentos`
- lets your user restart, shut down and change Wi-Fi without a password

**The first screen asks for your name and an optional password,** and nothing else works until you've done that. The first person is the owner, who can add and remove others by asking for "people". Without a password, anyone with a keyboard on the Pi, or any program on either computer while it's connected, can use it as you. While it's locked, the program answers nobody, not just the screen. Forgot a password? Log in to the Pi and run `~/.local/bin/agentos reset-lock`, or `reset-lock "Their name"` for someone else.

People are kept apart by this program, not by Linux. Everyone shares one Linux account, one Claude sign-in, Wi-Fi, sound and Bluetooth. Anyone who can log in to the Pi itself, or who takes the card, can read everyone's files. The screen has been tested with a virtual monitor, not a real one.

To keep it running when you're logged out without the monitor setup, run `loginctl enable-linger` on the Pi. It has been tested on a Raspberry Pi 4 (4 GB) with Debian 13, deployed from a Mac.

## How it fits together

| File | Job |
|---|---|
| `src/main.rs` | The command list, saved state and local web server |
| `src/agent.rs` | Runs Claude Code and passes its questions to you |
| `src/policy.rs` | Decides what is allowed, refused or asked |
| `src/local.rs` | Asks the built-in AI which command you meant |
| `src/wall.rs` | The wall around everything an agent runs |
| `src/undo.rs` | Git snapshots, kept outside the project |
| `src/voice.rs` | Speech to text |
| `src/sound.rs`, `src/bluetooth.rs` | Volume, speakers and Bluetooth devices |
| `sound/` | Sets up sound and Bluetooth on the Pi |
| `src/people.rs` | Who can use it, passwords and locking |
| `src/files.rs` | Browsing projects, and the trash |
| `src/wifi.rs` | Finding and joining Wi-Fi networks |
| `src/screen.html` | The whole screen |
| `screen/` | Everything that puts the screen on a monitor |

On the Pi, the owner's projects live in `~/projects`, the look in `~/.config/agentos/screen.conf`, and state and undo history in `~/.local/share/agentos`. Everyone else's are in `~/people`.

Run the tests with `cargo test`. They cover path checks, permission levels, command quoting, naming, undo, files and passwords. The wall, the agent runner and the screen have only been tested by hand.

## Next

1. Backups and updates
2. First-time setup and an image you can flash
3. Support for more AI companies, installed by asking
4. Use it safely from a phone
5. Training the built-in AI on these commands

## License

[MIT](LICENSE). See [THIRD_PARTY.md](THIRD_PARTY.md) for the work of others it uses. Not affiliated with Anthropic or Raspberry Pi.
