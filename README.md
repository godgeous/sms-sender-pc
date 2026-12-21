# Simple SMS

**Text from your Windows PC with its own SIM card.**

**Tiny:** each download is a single EXE of about 2 MB (x64 about 2.1 MB, ARM64 about 2.0 MB), with nothing to install.
**Can start with Windows:** so messages arrive without you opening it ([how](#start-with-windows)).

**[Download from Releases](https://github.com/godgeous/sms-sender-pc/releases)**

| Version | What you get |
|---|---|
| 2.1.0 | Latest: adds an About page, with puns |
| 2.0.1 | Scheduled SMS, and a second way of reaching USSD with clearer error messages |
| 2.0.0 | Everything, including scheduled (delayed) SMS |
| 1.0.0 | The same app without scheduled SMS |

Pick `x64` for Intel and AMD computers, `arm64` for Snapdragon.

Many laptops and tablets have a mobile broadband modem, but no comfortable way to use it
for text messages. Simple SMS is a small, modern app for exactly that. No phone to pair,
no account, no cloud service and no runtime to install.

![Simple SMS: only 2 MB](docs/1-hero.png)

## What it does

- **Messages:** send and receive SMS, grouped into conversations, with a character and segment counter
- **Reliable sending:** messages wait in a queue until the modem is ready, and failed ones can be retried
- **Send later:** schedule a message for a date and time (version 2)
- **Contacts:** save names and notes, with country flags for phone numbers
- **USSD codes:** check balances and data, answer menus, keep favourites and recent replies (depends on your provider)
- **Your style:** light and dark themes, adjustable text size
- **Stays out of the way:** notifications, a tray icon and optional start with Windows

![Send later](docs/2-send-later.png)

![A scheduled message waiting to go](docs/scheduled-message.png)

![Contacts](docs/contacts.png)

![Emoji picker](docs/emoji-picker.png)

![Light and dark themes](docs/3-light-theme.png)

![USSD codes, with some providers](docs/5-ussd.png)

![The About page](docs/6-about.png)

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

## Start with Windows

1. Run Simple SMS once from the folder where you want to keep it.
2. Find its blue speech-bubble icon near the clock on the taskbar. If it is hidden, click the **^** arrow.
3. Right-click the icon and choose **Start with Windows**. A tick shows it is on.

![The tray icon menu](docs/tray-menu.png)

It then starts hidden in the tray when you sign in. Choose the same item again to turn it off.
If you move the program, turn it off and on again.

## Send later

Type a message, click the clock beside the send button, pick a date and time, and click
**Schedule**. **Cancel** on the message stops it and gives you the text back. The app must be
running at that time (hidden in the tray is fine). If the time is missed by more than ten
minutes, the message is not sent; it is marked failed so you can choose to **Retry**.

## Build

Needs Rust and Visual Studio Build Tools with the Windows SDK.

```powershell
cargo build --release
```

## Tested on

| Device | Version |
|---|---|
| Surface Pro X | ARM64 |
| Lenovo ThinkPad X13s | ARM64 |
| Samsung Galaxy Book Go | ARM64 |
| Surface Go 2 | x64 |
| ThinkPad T14s Gen 4 | x64 |

SMS, including scheduled sending, has been tested on these devices.

**USSD codes do not work with every service provider.** Some providers still allow them; with others
you will see an error message even though SMS works.
Reports from other devices and networks are welcome.

## Licence

MIT. See [LICENSE](LICENSE).
