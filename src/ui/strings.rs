pub const TEXT_SIZES: [(&str, f32); 5] =
    [("Small", 13.0), ("Medium", 15.0), ("Large", 17.0), ("Extra large", 20.0), ("Huge", 24.0)];

pub const UNICODE_WARNING: &str = "Unicode text (emoji or accents) allows only 70 characters per segment instead of 160 - each extra segment is billed separately.";

pub const REFUSED_HINT: &str = "The carrier refused the message without giving a reason. An empty prepaid balance is the usual cause: receiving stays free, so incoming messages keep arriving normally.";

pub const EMOJI: &[(&str, &str)] = &[
    ("Smileys", "😀 😃 😄 😁 😆 😅 🤣 😂 🙂 🙃 😉 😊 😇 🥰 😍 😘 😗 😚 😋 😛 🤪 😜 🤗 🤔 🤐 😐 😑 😶 😏 😒 🙄 😬 😌 😔 😪 😴 😷 🤒 🥳 🥺 😢 😭 😤 😠 😡 😳 😱 😨 😰 😥"),
    ("Gestures", "👍 👎 👌 ✌️ 🤞 🤟 🤘 👏 🙌 👐 🤝 🙏 💪 👋 🤙 ☝️ 👆 👇 👈 👉 ✋ 🖐️ 🤚 👊 ✊ 🫰 🫡 🤲 💅 👀"),
    ("Hearts", "❤️ 🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❣️ 💕 💞 💓 💗 💖 💘 💝 💟 ✨"),
    ("Objects", "🎉 🎊 🎁 🎂 🍰 ☕ 🍵 🍺 🍻 🥂 🍕 🍔 🍜 🍚 🍎 🍌 🌸 🌹 🌻 🌴 ⭐ 🌟 🔥 💧 ☀️ 🌙 ☁️ 🌈 ⚡ ❄️"),
    ("Work", "📱 💻 ⌨️ 🖨️ 📞 ☎️ 📧 📩 📨 📬 📅 📆 ⏰ ⏳ 📌 📎 ✅ ❌ ⚠️ ❗ ❓ 💡 🔒 🔑 🔍 📊 📈 📉 💰 🏦 🚗 ✈️ 🏠 🏢 🎯 🔔 🔕 ♻️ 🆗 🆕"),
];
