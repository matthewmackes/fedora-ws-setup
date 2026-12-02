# Media Center remote layout

Generated from `mde-leanback/src/mce.rs` (the 2005 Windows Vista Media Center remote standard). The same table drives the remote in
its native mode, the remote in keyboard mode, and a real keyboard.

| Button | Does | Native code | Keyboard / keyboard-mode shortcut | Other keys |
|---|---|---|---|---|
| Start (green button) | Home | 226, 172, 393 |  | Super_L, Super_R |
| Back | Back | 158, 174 |  | BackSpace, Escape, XF86Back |
| More | Info | 358, 130 | Ctrl+D | i, I, XF86Info |
| Up | Up | 103 |  | Up, KP_Up |
| Down | Down | 108 |  | Down, KP_Down |
| Left | Left | 105 |  | Left, KP_Left |
| Right | Right | 106 |  | Right, KP_Right |
| OK / Enter | Ok | 352, 353, 28 |  | Return, KP_Enter, ISO_Enter |
| Clear | Back | 111 |  | Delete |
| Volume + | VolumeUp | 115 |  | F10, XF86AudioRaiseVolume |
| Volume - | VolumeDown | 114 |  | F9, XF86AudioLowerVolume |
| Mute | Mute | 113 |  | F8, XF86AudioMute |
| Channel + | ChannelUp | 402 |  | XF86ChannelUp |
| Channel - | ChannelDown | 403 |  | XF86ChannelDown |
| Record | Red | 167 | Ctrl+R |  |
| Play | Play | 207 | Ctrl+Shift+P |  |
| Pause | Pause | 119, 201 | Ctrl+P |  |
| Stop | Stop | 166, 128 | Ctrl+Shift+S | XF86AudioStop |
| Rewind | SeekBack | 168 | Ctrl+Shift+B | XF86AudioRewind |
| Fast forward | SeekForward | 208 | Ctrl+Shift+F | XF86AudioForward |
| Replay | Previous | 165, 412 | Ctrl+B | XF86AudioPrev |
| Skip | Next | 163, 407 | Ctrl+F | XF86AudioNext |
| Guide | Guide | 365, 362 | Ctrl+G | g, G, XF86Guide |
| Live TV | Guide | 377 | Ctrl+Shift+T |  |
| Recorded TV | Menu |  | Ctrl+O |  |
| DVD menu | Menu | 369, 389 | Ctrl+Shift+M | Menu, XF86MenuKB |
| Subtitles / captions | Subtitles | 370 | Ctrl+U |  |
| Audio / language | Audio | 392 | Ctrl+Shift+A |  |
| Red | Red | 398 |  | F1, XF86Red |
| Green | Green | 399 |  | F2, XF86Green |
| Yellow | Yellow | 400 |  | F3, XF86Yellow |
| Blue | Blue | 401 |  | F4, XF86Blue |
| Standby | Sleep | 142 |  |  |
| Number keys 0-9 | Digit | 2-11, 512-521 |  | 0-9 |

Behaviour that goes with the layout: Replay jumps back 7 seconds and Skip forward 30 seconds in a film or episode (previous/next track in
Music); Channel +/- and Page Up/Down step to the neighbour; Clear deletes a typed digit; More shows details and then the options; the green
Start button always returns Home; Back goes back one screen and at Home opens Sleep / Restart / Power off.
