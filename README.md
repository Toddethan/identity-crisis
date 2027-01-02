![Identity Crisis](assets/readme-banner.webp)

# Identity Crisis

A guessing game for voice chat. Everyone gets a secret character that all the
other players can see. Ask yes/no questions out loud until you work out who you
are.

**[Download for Windows](https://github.com/Toddethan/identity-crisis/releases/latest/download/identity-crisis.exe)**

## Play

1. Everyone downloads the game, and presses **Check for updates** in **Settings** if
   they already have it, so all players are on the same version.
2. Type your name the first time you open the game. It's remembered after that, and
   you can change it in **Settings**.
3. One person clicks **Host a game**. If Windows Firewall asks, allow access.
4. The host reads out the 6-character lobby code, and friends type it under **Join
   a game**. On the same network, the game appears there by itself.
5. The host clicks **Start game**.

## Rules

- Each round has a category, such as Super fast or Video games, and everyone's
  character fits it. The host can leave them all on **Random**, where none repeats
  until all have been used, or click **Choose for each round**. The next category
  can also be changed between rounds. History and legends only come up when chosen.
- On your turn, ask the others questions out loud and type who you think you are.
  Press **Next turn** when you're done.
- Wrong guesses cost nothing. Small typos and nicknames are fine.
- You earn 100 points for each player you beat. With four players that is 300,
  200, 100 and 0.
- The host picks who has to guess it before a round ends: **Only the first**, **All but
  the last**, or **Everyone**. Points work the same way in all three.
- **Hint** answers one or two yes/no questions about your character. Hints are picked
  to be about as strong for everyone, and never leave just one answer. You get one each round, at
  any time, and it takes 10 points off what you earn for that character. Everyone
  sees that you used it, but not what it said.
- **Suggest a question** pops up an idea. Press Yes or No to save the answer under
  **What I know**. **My notes** is for anything else.
- Click a player's card to see their character. Click the picture to enlarge it, or
  **Show answer sheet** for quick yes/no answers.
- Click the face by the **Next turn** button, or in the bottom right corner on other
  screens, to pop an emote on your card for everyone to see. Keys 1 to 8 do the same
  when you aren't typing.
- If your connection drops, click **Rejoin** to get your score and character back.

In **Computer answers** mode, everyone hunts the same hidden character and the
computer answers the questions. It also works for one player.

## Try it alone

Click **Settings**, then **Test with bots**. Three bots join a game only you can see.
They take turns, guess, and answer your suggested questions. **Peek at my card**
shows your own character. You can add more bots in the lobby.

## Sound

The volume slider is at the top of the menu and of every game. **Sound** next to
it has separate levels for the music, the sound effects and the bells that say
it's your turn. The game remembers them.

The menu music is Skyline Lounge and the game music is Shuffling Cards, both by
dreamyBoulevard87. The sound effects are made by `assets/sounds/make_sounds.py`,
which rebuilds them after you change it.

## Friends

Everyone plays with lobby codes just as before. Friends skip the typing.

- In a game, click **...** on someone's card, then **Add friend**. Or click
  **Friends** and tell them your friend code, such as K7M4-QX9P. Yours never changes.
- They have to accept. After that, you each see when the other is online.
- Click **Join** beside a friend who's in a game, or **Invite** to bring them into
  yours. You can only invite friends who have the game open.

There's no account and no server that keeps your list. It's saved on your computer
in `%APPDATA%\identity-crisis\friends.json`, which also holds the key that proves
you're you, so don't share that file. Friends can see when you're online and can
join any internet game you're in. Removing one stops both.

## Discord picture

Click **Use my picture** under **Discord picture** in **Settings** to show it by your name in
every game. The Discord app has to be open and signed in on the same computer. There's
no login, and the game can't read your messages or change your account. Other players
get a small copy of the picture, not your Discord name or ID. It's off until you turn
it on.

## Add pictures

Only the host needs pictures. Players get them automatically.

Click **Settings**, then **Add pictures**, and drag an image file onto a character. Or click a
character and press Ctrl+V to paste an image copied from the web. Dropping several
files at once matches them by file name, such as `Mario.png`.

You can also use a whole folder of pictures with names such as `spider_man.png`,
sorted into folders if you like. Call it `characters` and put it next to the game
or in `Documents\identity-crisis`, or click **Choose folder** and pick any folder.

Pictures added in the game are kept in the `pictures` folder and used first. Replaced and removed
ones move to `pictures\_removed`.

## Updates

**Check for updates** in **Settings** looks for a newer version. If there is one,
it downloads, installs and restarts by itself. Pictures are left alone.

## How internet play works

Players connect directly when their routers allow it. Otherwise the game goes
through free public relays run by n0.computer, the makers of the iroh library.
Traffic is encrypted either way. The relays are meant for hobby use and come with
no uptime guarantee.

The lobby code is new for each game. Anyone who has it can join, and players who
connect directly can see each other's IP address, so share it with people you
trust. The host can remove a player with the **...** button on their card.

## Privacy and terms

There are no accounts, ads or tracking. The [privacy policy](PRIVACY.md) says what the
game keeps and what other players and services can see. The [terms of service](TERMS.md)
are the rules for using the game. The game asks you to accept both the first time it
opens, and doesn't go online until you do. You can read them again in **Settings**.

## Work on it in VS Code

Open this folder in VS Code and install the **rust-analyzer** extension. Rust 1.95
or later is required (`rustup update`). In the terminal (Ctrl+`):

- `cargo run` builds and starts the game.
- `cargo build --release` makes `target\release\identity-crisis.exe` to share.
- `cargo test` runs the tests.

To use the debugger, also install **CodeLLDB**, open `src/main.rs` and click
**Debug** above `fn main`.

To try multiplayer on one computer, open the game twice: host in one window and
join from the other.

## Change the characters

Edit `characters.json` (pop culture) or `history.json` and rebuild. To use your own
list without rebuilding, put an edited copy next to `identity-crisis.exe` on the
host's computer, named `my-characters.json` or `my-history.json`.

- `yes` lists everything that is true about a character. Each entry is a question
  id or a category tag.
- `aliases` lists other names that count as a correct guess.
- `details` is shown on the character's card.
- `groups` lists the round categories. Everyone with that tag is in it.

## Publish a new version

Raise `version` in `Cargo.toml`, commit and push to `main`. GitHub builds the
Windows program, runs the tests and publishes it as a release. A push that keeps the
same version is built and tested but not published.

## Code

| File | Contents |
| --- | --- |
| `characters.json`, `history.json` | Questions and characters |
| `src/characters.rs` | Loads the lists and understands typed guesses |
| `src/game.rs` | Turns, guesses and scoring |
| `src/net.rs` | Hosting, joining and finding games |
| `src/online.rs` | Lobby codes and internet connections |
| `src/pictures.rs` | Saves, finds and shrinks pictures |
| `src/app.rs` | The window |
| `src/discord.rs` | The player's Discord picture |
| `src/privacy.rs` | Shows `PRIVACY.md` and `TERMS.md` and asks people to accept them. Raise a `version` there to ask again |
| `src/splash.rs` | The studio logo at the start, `assets/studio.webp`, which bursts into wood chips. `assets/make_wood.py` draws the wood |
| `src/emotes.rs` | The emotes, drawn by `assets/make_emotes.py` |
| `src/pictures_screen.rs` | The Add pictures screen |
| `src/art.rs` | Logo, icons, patterns and fonts from `assets/` |
| `src/update.rs` | Checks GitHub for new versions and installs them |
| `src/sound.rs` | The "your turn" chime |
| `tests/` | Games played over real connections |

The Montserrat font is included under the SIL Open Font License, in
`assets/fonts/OFL.txt`.
