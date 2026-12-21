# Simple SMS

**Text from your Windows PC with its own SIM card.**

Many laptops and tablets have a mobile broadband modem, but no comfortable way to use it
for text messages. Simple SMS is a small, modern app for exactly that. No phone to pair,
no account, no cloud service and no runtime to install.

![Conversations in the dark theme](docs/conversations.png)

## What it does

- **Messages:** send and receive SMS, grouped into conversations, with a character and segment counter
- **Reliable sending:** messages wait in a queue until the modem is ready, and failed ones can be retried
- **Contacts:** save names and notes, with country flags for phone numbers
- **USSD codes:** check balances and data, answer menus, keep favourites and recent replies
- **Your style:** light and dark themes, adjustable text size
- **Stays out of the way:** notifications, a tray icon and optional start with Windows

![Contacts](docs/contacts.png)

![Emoji picker](docs/emoji-picker.png)

![A light theme](docs/light-theme.png)

![USSD codes with a menu](docs/ussd-codes.png)

*The screenshots show demo mode with invented data.*

## Requirements

- Windows 10 (2004 or later) or Windows 11
- A mobile broadband modem with an active SIM
- x64 or ARM64

No modem? Start it with `--demo` to look around.

## Use

Run the program from a permanent folder. Closing the window hides it to the tray; messages
only arrive while it is running. **Ctrl+Enter** sends. Messages are stored on your computer,
in `%LOCALAPPDATA%\smsmanager.db`.

## Build

Needs Rust and Visual Studio Build Tools with the Windows SDK.

```powershell
cargo build --release
```

## Status

This is an early release. It has not yet been widely tested on real modems and networks,
and the ARM64 build has not been tried on an ARM computer. Reports of what works and what
does not are welcome.

## Licence

MIT. See [LICENSE](LICENSE).
