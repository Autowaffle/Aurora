# Steam features in games started by Water

Games built with Steamworks call into Steam while they run: who is signed
in, achievements, cloud saves, friends. Before this, games started by
Water found no Steam and said "no connection to Steam" (or quit).

The game page shows how a Steam game will start. Water prefers the
windowless host when online and with Steam's engine and the host helper
available. On Linux, the official-client setting overrides that default.

To choose a route for one game, open **Properties → General → Launch with**
or **Compatibility → Launch with** in Big Picture. **Auto** follows the
global setting and the game's usual launch rules. **Official Steam** sends
that game's app ID to the full Steam client. Water starts Steam quietly if
needed and closes it after the game exits only if Water started it.

| Route | Steam features from |
|---|---|
| Windowless Steam host | The engine in your own Steam installation |
| Official Steam client | The full Steam client |
| Water fallback for supported games without anti-cheat or Steam DRM | Water's own 32-bit or 64-bit `steamclient` |
| Plain start for compatible games | None |

Water asks for confirmation the first time it starts each detected anti-cheat
game through the host. Continuing saves that acknowledgement for the game.

## Proton game libraries

Water runs on Linux. The `steamclient` crate builds two DLLs loaded by games
inside Proton. The launcher uses a separate Steam compatibility directory
and passes a per-launch token to the game. The libraries communicate with
Water over loopback TCP. Native Linux games use the installed Steam engine.

### Building the Proton libraries

Install both MinGW-w64 GCC cross-compilers on Linux. CI uses MinGW-w64 11
from Ubuntu 24.04's `gcc-mingw-w64-x86-64` and `gcc-mingw-w64-i686` packages.
Ubuntu 22.04's MinGW-w64 8 lacks `GetHostNameW@8` for the 32-bit build.

From the repository root run

```sh
rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu
tools/build-proton-client.sh
```

This puts `steamclient32.dll` and `steamclient64.dll` next to the release
binary in `target/release/`. You can skip this step to use the desktop app
or play through the installed Steam engine.

### Steamworks interfaces

Interface layouts were read from the flat-API wrappers
(`SteamAPI_ISteamX_Method` → `call [vtable+offset]`) of the `steam_api.dll`
and `steam_api64.dll` of 22 Steamworks SDK releases (the redistributables
Steamworks.NET ships with each release, SDK 1.3x to 1.6x) and games on the
dev PC: 91 interface versions, every one with the same slots on both
bitnesses and, for 32-bit, the bytes each method pops. Two details matter:
MSVC puts overloads in reverse order (`GetStatFloat` before
`GetStatInt32`), and a few exports are inline helpers that call another
method (`InitRelayNetworkAccess` calls `CheckPingDataUpToDate`,
`SetGlobalConfigValue*` call `SetConfigValue`), so the slot belongs to the
method they call. Valve sometimes appended methods without a new version
number; the tables keep the longest list. Versions older than all of these
(`SteamClient014–016`) use the nearest layout.

### 32-bit games

32-bit games call interface methods with
`thiscall`: `this` in ECX, arguments on the stack, popped by the method. The
DLL keeps one C implementation for both: on x86 every vtable slot is a small
trampoline generated at start-up that copies the arguments, calls the C
function with `this` first and pops exactly the bytes the real method pops.
Those byte counts come from the flat-API thunks of a 32-bit `steam_api.dll`
(`tables32.rs`, read from Human Fall Flat's copy). Tested: Human Fall Flat
(32-bit, SDK ~1.50) starts signed in, with its stats, and the Spacewar probe
built for 32-bit passes the same checks as 64-bit (stats, auth tickets
validated by Steam, encrypted tickets, lobbies).

### What works

- **Signing in**: `SteamAPI_Init` succeeds; your SteamID, persona name,
  level, country, Steam UI language; `BIsSubscribed`, owned apps and your
  DLC for the game; app id, install folder, build id and beta branch.
- **Stats and achievements**: loaded with the game's schema
  (`ClientGetUserStats`), read, set, cleared, stored
  (`ClientStoreUserStats2`). `UserStatsReceived`, `UserStatsStored` and
  `UserAchievementStored` callbacks fire like on Steam. Other players' stats
  (`RequestUserStats`), current player count.
- **Steam Cloud (API files)**: `ISteamRemoteStorage` reads and writes
  `<Steam>/userdata/<account>/<app>/remote/`, which Water syncs with
  Steam Cloud before the game starts and after it closes (Auto-Cloud games
  were already covered).
- **Friends**: friends list, names, online state, what they're playing.
- **Rich presence**: what the game sets is sent to Steam, so friends see it.
- **Playing status and playtime**: Water reports the game as played.
- **In-game overlay**: in D3D11, D3D12, D3D9/D3D9Ex, OpenGL, and Vulkan games
  our steamclient draws Water's Shift+Tab overlay inside the game, like
  Steam's, and sends the game `GameOverlayActivated_t` when it opens and
  closes. While it's open the game doesn't get mouse or keyboard input. Games
  whose API hook isn't active (including Vulkan loaders that resolve
  `vkGetInstanceProcAddr` purely via `GetProcAddress` without a separate
  implicit Vulkan layer JSON) automatically fall back to the separate overlay
  window. Set `STEAMINRUST_NO_INGAME_OVERLAY=1` to turn the in-game one off.
- **Invites**: the game's lobby and its rich presence `connect` decide what
  the friend menus offer ("Invite to lobby", "Invite to game", or just
  "Invite to play"). All are sent as Steam's own chat invites.
- **Overlay links**: "open web page" and "open store page" open in your
  browser.
- **Multiplayer sign-in (auth tickets)**: `GetAuthSessionTicket` builds
  tickets like Valve's client (a game connect token Steam sends at sign-in,
  a session header, the game's ownership ticket) and registers them with
  Steam (`ClientAuthList`), so game servers and Epic Online Services can
  check them; `GetAuthSessionTicketResponse` fires once Steam accepted it.
  As a host, `BeginAuthSession` asks Steam about another player's ticket
  (`ValidateAuthTicketResponse`). `CancelAuthTicket` / `EndAuthSession`
  withdraw them, and they're dropped when the game closes. Encrypted app
  tickets (`RequestEncryptedAppTicket`) come from Steam. Tested with
  Spacewar: Steam validated our ticket ("OK", owner = the account).
  `GetAuthTicketForWebApi` returns the same kind of ticket; services that
  check the identity string may still refuse it (not tested yet).
- **Lobbies and matchmaking** (`ISteamMatchmaking`): Steam's real lobbies,
  through Water's connection to Steam's matchmaking service (the
  messages carry the game's app id in `routing_appid`, which is how Steam
  routes them). Create, join, leave, search with string/number/near/slot/
  distance filters and result counts, lobby and member data, owner, member
  limit and type, invites, lobby chat. What Steam pushes (lobby data,
  members joining and leaving, chat, game server) reaches the game through
  a long-poll on the pipe as the usual callbacks (`LobbyEnter_t`,
  `LobbyDataUpdate_t`, `LobbyChatUpdate_t`, `LobbyChatMsg_t`,
  `LobbyGameCreated_t`). These are the same lobbies players on the official
  client see. Tested on Spacewar: create → set data → Steam's push → found
  by a filtered search → leave.
- **P2P with players on the official client** (`ISteamNetworking`:
  `SendP2PPacket`, `ReadP2PPacket`, `IsP2PPacketAvailable`,
  `AcceptP2PSessionWithUser`, session state). Valve's client still runs
  this API on libjingle 0.4.0 (the Google Talk P2P library; its sources are
  in Steam's client build as `src/external/libjingle-0.4.0`), not on
  SteamNetworkingSockets, and Water speaks the same protocol
  (`crates/steamclient/src/jingle.rs`, `pseudotcp.rs`):
  one `ClientP2PConnectionInfo` per candidate in Valve's serialization,
  libjingle's STUN connectivity checks (RFC 3489, username fragments),
  Valve's "mixed" socket (`[0]` unreliable / `[1]` PseudoTcp segment,
  `0xBEEFFACE` to close), a port of libjingle's PseudoTcp (conversation 0)
  for reliable packets with `[u32 length]` framing, and Valve's packet
  header (`[0][data]` on channel 0, `[1][i32 channel][data]`). Official
  players behind NAT offer a candidate on Valve's libjingle relay servers;
  those forward to the player anything carrying their binding's name, so
  Water reaches them through the relay with no relay account of its
  own, and it works behind any NAT on our side. Each official peer gets
  its own UDP socket (players on one relay share its address). Tested
  live: Human Fall Flat joined a public lobby hosted by an official-client
  player; the session opened through Valve's relay in Chicago and the game
  loaded the host's level ("Siege", 2 players). Hosting for official
  players uses the same code (tested against a stand-in libjingle peer
  over real UDP in both directions; not yet live).
- **P2P between Water players** (the same API). Each side learns its LAN and
  public (STUN) addresses, the two exchange them with a random session
  token through Steam (a lobby message addressed to that player when both
  are in a lobby, plus Steam's `ClientP2PConnectionInfo`), then connect
  directly with UDP hole punching. Reliable sends get sequence numbers,
  acks, retransmission, in-order delivery and fragmentation (up to 1 MB);
  unreliable ones go as they are (up to 1200 bytes, like Steam).
  `P2PSessionRequest_t` on the first packet, `P2PSessionConnectFail_t`
  after 15 s without an answer. Tested in-process with two endpoints; a
  real two-player test needs a second account.
- **Leaderboards**: find / find-or-create, name, entry count, sort and
  display type, download (global, around the player, friends, given users)
  with details, upload scores. Tested: Spacewar's "Feet Traveled" (top 5).
- **Global achievement percentages**: `RequestGlobalAchievementPercentages`,
  `GetAchievementAchievedPercent`, most-achieved iteration.
- **Avatars**: `GetSmall/Medium/LargeFriendAvatar` (32/64/184 px) with
  `GetImageSize` / `GetImageRGBA`; `AvatarImageLoaded_t` when one arrives.
- **HTTP** (`ISteamHTTP`): requests made by Water for the game (GET,
  POST, …; headers, parameters, raw bodies, timeouts; body and headers of
  the answer; `HTTPRequestCompleted_t`).
- **Networking sockets and messages** (`ISteamNetworkingSockets`,
  `ISteamNetworkingMessages`, the networking utils games wait on): P2P
  connections by Steam ID and virtual port (listen, connect, accept, close,
  status callbacks, reliable and unreliable messages up to 512 KB, poll
  groups, real-time status with measured ping, socket pairs, connecting to
  yourself) and per-user message sessions with their request/failed
  callbacks. Connections to other players speak Valve's own
  SteamNetworkingSockets protocol, ported from the open-source
  GameNetworkingSockets (`crates/steamclient/src/gns/`), so they work with
  players on the official client as well as between Water players:
  - a certificate Steam signs for our Ed25519 key
    (`ClientNetworkingCertRequest`, EMsg 5621, raw 32-byte public key and
    the game's app id), fetched once per game in about 0.3 s;
  - ConnectRequest / ConnectOK and ICE details in
    `CMsgSteamNetworkingP2PRendezvous` signals through Steam
    (`ClientP2PConnectionInfo.rendezvous`), with their reliable-message acks;
  - X25519 key exchange signed with the certificate key, Valve's
    HMAC-SHA256 key derivation, AES-256-GCM packets;
  - SNP inside the packets: reliable stream with message framing,
    unreliable segments, acks with nack blocks, stop-waiting, retransmits;
  - ICE for the direct path the way Steam's WebRTC-based ICE runs it (ufrag
    from the connection id, 5-character password, SDP candidate lines,
    STUN checks with MESSAGE-INTEGRITY and FINGERPRINT; the side that
    accepts is the controlling agent). Our public address comes from Valve's
    STUN server.
  ISteamNetworkingMessages sessions are P2P connections on virtual port
  0x7fffffff with Valve's 5-byte channel header; when both players start a
  session at once, one side becomes the server the same way Valve resolves
  it. GameNetworkingSockets-style config callbacks (function pointers set
  with `SetConfigValue`) run during `SteamAPI_RunCallbacks`. Tested: unit
  tests for the crypto, SNP (with loss), ICE (including the RFC 5769 STUN
  vectors) and a full connection; two processes over real UDP (`p2p_pair`
  example: sockets, a messages session, a 200 KB message, closing); a real
  Valve-signed certificate for Spacewar and for Content Warning. Not yet
  tried against a player on the official client (see below).
- **Workshop** (`ISteamUGC`): queries (a user's lists, all items ranked or
  by text, tags, tag groups, key-value tags, dates, page or cursor, details
  by id) with every result getter; the player's subscriptions;
  subscribe/unsubscribe, favorites and votes; item downloads into
  `steamapps/workshop/content/<app>/<item>` from the content servers (or a
  legacy item's file URL) with `DownloadItemResult_t` / `ItemInstalled_t`.
  Subscribed items missing on disk download when the game first asks for
  its subscriptions, like Steam does. Tested on Spacewar's Workshop: 50 of
  6325 items with details, one downloaded.
- **Inventory** (`ISteamInventory`): the player's items (all, or by id) with
  their properties, playtime drops, promo items, consuming, crafting
  (`ExchangeItems`), stack splits and merges, dynamic property updates,
  `SerializeResult`. Tested: Spacewar's 7 items on the test account.
- **Server browser** (`ISteamMatchmakingServers`): internet lists from
  Steam's master server, each server then asked for its state and ping with
  A2S_INFO; LAN lists by broadcast; ping, player and rules queries. Results
  reach the game's response objects on its thread. Tested: 2185 Team
  Fortress 2 servers, 1770 answering with real pings; players and rules of
  one server.
- **Screenshots** (`ISteamScreenshots`): `WriteScreenshot` and
  `AddScreenshotToLibrary` save a JPEG and thumbnail into
  `userdata/<account>/760/remote/<app>/screenshots`; `TriggerScreenshot`
  asks the game when it hooked screenshots, else captures the game's window.
- **Steam Input** (`ISteamInput`, `ISteamController`): Xbox-style pads
  through XInput, mapped to the game's actions by its Steam Input bindings:
  the player's own config, their Workshop choice per controller type, a
  config the game ships, or the game's official configs from its app info.
  Action sets and layers, digital and analog actions, origins, rumble.
  Without bindings no controller is reported, so the game keeps its own
  controller support. Tested: Spacewar's bindings found and parsed (no pad
  was connected for a button test).
- **Callbacks and call results**: both the `Steam_BGetCallback` path
  (steam_api's manual dispatch) and `ISteamUtils::GetAPICallResult`.

### What doesn't (yet)

- **Networking sockets and messages through Valve's relays** (Steam
  Datagram Relay). Connections to official-client players work when the
  direct (ICE) path is allowed. The official client's default "Steam
  Networking" setting shares IP addresses with friends but usually routes
  strangers through Valve's relays, and Water has no relay client: a
  connection that needs a relay ends after the route search with a NAT
  traversal end reason. Two players who are both behind strict
  (symmetric) NATs have the same problem, since there's no relay to fall
  back on. Untested so far: a live connection with an official-client
  player (Content Warning's random games run on Photon and never use Steam
  networking; a friend lobby is needed).
- **Connecting by IP address** (`ConnectByIPAddress`, dedicated servers):
  Steam's sockets speak Valve's encrypted UDP protocol to those servers;
  Water doesn't implement it, so these connections fail at once with
  a clear end reason instead of hanging. Listen sockets by IP get only P2P
  connections.
- **Game servers** (`ISteamGameServer`, `ISteamGameServerStats`): local/listen
  server lifecycle (`InitGameServer`, `LogOnAnonymous`, `LogOff`, metadata,
  A2S_INFO / A2S_PLAYER / A2S_RULES query responder, fail-closed Steam auth
  ticket validation via `BeginAuthSession`, and `ISteamGameServerStats`) is
  implemented; public Valve master-server listing still needs a separate
  game-server CM connection, and `BSecure` stays `false` (fail-closed).
- **Workshop publishing** (`CreateItem`, `StartItemUpdate`, `SetItem*`,
  `SubmitItemUpdate`, `GetItemUpdateProgress`, `DeleteItem`): creates items
  via `PublishedFile.Publish#1`, uploads preview images and single-file
  content via Steam Cloud shared files, and commits via
  `PublishedFile.Update#1`. Multi-file Workshop depot uploads are not yet
  supported.
- **Inventory**: item definitions try CM `Inventory.GetItemDefMeta#1` and
  `IInventoryService/GetItemDefMeta/v1` (with an account web access token),
  fetch `IGameInventory/GetItemDefArchive/v0001` with bounded reads, and cache
  by `(app_id, digest)` locally; buying items needs Steam's overlay checkout;
  another player's serialized result can't be checked (Valve's signature), so
  `DeserializeResult` reports `k_EResultFail`.
- **Screenshots** stay on this PC: Steam's client uploads them and lists
  them in its own index.
- **Steam Input**: gyro and accelerometer (`GetMotionData`) are bridged from
  SDL3 pads; trackpads, mouse modes, haptics other than rumble and the binding
  panel (Steam's overlay configurator) are not yet supported.
- **Server browser**: friends, favorites, history and spectator lists come
  back empty.
- **The overlay**: Water's own Shift+Tab overlay, not Steam's. Global
  stats (`RequestGlobalStats`): "failed".
- **Joining from the friends list** (`GameLobbyJoinRequested_t`,
  `+connect_lobby`) isn't wired to Water's friends list yet; join from
  the game's own lobby browser.

## Anti-cheat and the official Steam fallback

Detected anti-cheat games use Valve's engine through the windowless host or
the official Steam client. The headless launch warning covers launch failures,
kicks and bans.

Detection (`launch::anti_cheat`), safe side when unsure:

- Steam's store category 8 "Valve Anti-Cheat enabled";
- launch options or files in the install folder (three levels deep) named
  like `EasyAntiCheat`, `start_protected_game.exe`, `eac_launcher`,
  `BattlEye`, `BEService`, `EAAntiCheat`, PunkBuster, XIGNCODE, GameGuard,
  EQU8, ACE, FACEIT, RICOCHET and other known names, or anything with
  "anticheat" in it;
- an install folder that can't be read.

Water finds Steam on the PATH or in the Steam folder. If Steam is closed,
Water starts it with `-silent -applaunch <appid>` so the launch request survives
startup. If Steam is already open, Water waits for sign-in before requesting the
game. Water ignores setup processes marked `Install=1` while waiting for the game.

## Testing

- `cargo test --workspace --exclude steamclient` runs the Linux tests.
- `crates/steamclient/examples/probe.rs`: a fake game that loads a real
  `steam_api64.dll` (or `steam_api.dll` when built for 32-bit) and prints
  what Steam answers. `--lobby`, `--ticket`, `--extras` (leaderboards,
  percentages, avatar, HTTP), `--unlock`, `--stat`, `--cloud`,
  `--sockets`. With `--direct <steamclient.dll> --test ugc|inventory|servers|input|lobbies`
  it loads our DLL without steam_api and checks one area through the
  vtables (read-only on the account, except one Workshop item download).
- `probe --direct <steamclient.dll> --test cert` (attached with
  `steamclient_attach`): asks Steam for a networking certificate; the DLL
  log shows the result.
- `crates/client/examples/steamclient_attach.rs <appid> <dir> <probe> [args]`:
  signs in and attaches the probe with `Command::AttachGame`, without
  launching a game or reporting one as played (so a game running on
  another PC isn't disturbed).
- `crates/client/examples/p2p_pair.rs <probe> <dll>`: plays Steam for two
  made-up players and runs two probes against each other over real UDP
  (networking sockets and messages); no account needed.
- `crates/client/examples/steamclient_test.rs <appid> <install dir>`: signs
  in with the saved account and starts a game exactly like the Play button.
  `STEAMINRUST_STEAMCLIENT64=<dll>` picks the DLL,
  `STEAMINRUST_STEAMCLIENT_LOG=<file>` logs every interface the game asks for.
  A Steam Cloud conflict holds the launch like in the app;
  `STEAMINRUST_TEST_CLOUD=local` (or `cloud`) settles it that way.
