# Changelog

## [0.41.0](https://github.com/pdecat/taimux/compare/v0.40.3...v0.41.0) (2026-12-29)


### Features

* a live row ends with how long ago its session last spoke ([fec02c1](https://github.com/pdecat/taimux/commit/fec02c1266dfe7385799aaefc2ee47de8514d428))


### Bug fixes

* a run a schedule started no longer moves a session up the list ([5af985e](https://github.com/pdecat/taimux/commit/5af985efbf567fc09065eb43df17250dcb221cf0))
* the past list leaves out conversations open on another host ([c7e9144](https://github.com/pdecat/taimux/commit/c7e914434f96636c9110fdbdbe6e9a4d7ae7923e))

## [0.40.3](https://github.com/pdecat/taimux/compare/v0.40.2...v0.40.3) (2026-12-23)


### Bug fixes

* sessions sort by when they last spoke, not by when a file was touched ([c2d2957](https://github.com/pdecat/taimux/commit/c2d295757c9d8ef644374ff7c0406441e13ce6d7))

## [0.40.2](https://github.com/pdecat/taimux/compare/v0.40.1...v0.40.2) (2026-12-22)


### Bug fixes

* a background session is found by what was said in it ([9d5657e](https://github.com/pdecat/taimux/commit/9d5657e8c669ddc88476c556747d677f7eba6119))

## [0.40.1](https://github.com/pdecat/taimux/compare/v0.40.0...v0.40.1) (2026-12-22)


### Bug fixes

* the model shown is the one a session is on after a resume ([8b28455](https://github.com/pdecat/taimux/commit/8b284552653777f4710072e873aea7cc2fac594e))
* two restart runs no longer work the same panes at once ([10d0e07](https://github.com/pdecat/taimux/commit/10d0e078053ef71f083cb97e548e48ba16631c13))

## [0.40.0](https://github.com/pdecat/taimux/compare/v0.39.0...v0.40.0) (2026-12-22)


### Features

* the F12 and Ctrl-o menus are moved in with the arrows ([16c9bc2](https://github.com/pdecat/taimux/commit/16c9bc26d0aa47f5ad3660ea2bf01dc68e6fafbd))


### Bug fixes

* the picker's header is worded to fit the popup it is in ([73f8026](https://github.com/pdecat/taimux/commit/73f8026c101fe707686c3a442e84c7f1a3534dce))

## [0.39.0](https://github.com/pdecat/taimux/compare/v0.38.0...v0.39.0) (2026-12-22)


### Features

* a row shows the model and effort its session is on, where there is room ([6d6a08f](https://github.com/pdecat/taimux/commit/6d6a08f9e69a092028dec6de8a8fd388f5e45ec1))

## [0.38.0](https://github.com/pdecat/taimux/compare/v0.37.0...v0.38.0) (2026-12-22)


### Features

* `taimux model` moves every session on one model to another ([e9a9a46](https://github.com/pdecat/taimux/commit/e9a9a46b96bc1eb624aa5afbfd32ab57673673fd))
* F12 in the picker moves every session on one model to another ([cd8ec64](https://github.com/pdecat/taimux/commit/cd8ec64f6a61c329243b19dab71d8cb59b10c630))


### Bug fixes

* a restarted session comes back at the effort it was on ([fe972aa](https://github.com/pdecat/taimux/commit/fe972aae631260a611d53d9b9455aa90d4215d64))

## [0.37.0](https://github.com/pdecat/taimux/compare/v0.36.0...v0.37.0) (2026-12-21)


### Features

* a past session resumes in its own pane when that pane sits idle at a shell ([8c65f54](https://github.com/pdecat/taimux/commit/8c65f5479c3a04b5be2fb52054b5a5d07a2f96ac))
* a past session resumes in the window it ran in, and a window it opens is named ([9583876](https://github.com/pdecat/taimux/commit/95838764479352d209950b6095103a6ea75fa24f))
* places are seeded from tmux-resurrect's saves, and `taimux places` lists them ([28ddda4](https://github.com/pdecat/taimux/commit/28ddda49d27b552e319612b1a57e4798a73f6768))

## [0.36.0](https://github.com/pdecat/taimux/compare/v0.35.1...v0.36.0) (2026-12-21)


### Features

* a restart that fell short says why on its row ([41ca28b](https://github.com/pdecat/taimux/commit/41ca28bcaee69b09ec3b959e1ea1bfe2bc4248ce))


### Bug fixes

* a host's search index drops the panes it no longer has ([b829736](https://github.com/pdecat/taimux/commit/b8297368187050c6b302359899403e2d6495e83d))
* a session a restart leaves alone is named with its exact cause ([1b7530c](https://github.com/pdecat/taimux/commit/1b7530c7842c8f150d38460a7eb720bc18452ec8))
* F7 restarts the highlighted session even when it is already current ([1d78952](https://github.com/pdecat/taimux/commit/1d78952e6b5530deeeb281f1adce520d5a66a090))

## [0.35.1](https://github.com/pdecat/taimux/compare/v0.35.0...v0.35.1) (2026-12-21)


### Bug fixes

* a conversation resumed by path from another directory has a transcript ([64161b1](https://github.com/pdecat/taimux/commit/64161b19182c1f53e80014df6b2f95b99d521fed))

## [0.35.0](https://github.com/pdecat/taimux/compare/v0.34.0...v0.35.0) (2026-12-21)


### Features

* the picker opens with only this machine's sessions ([c139477](https://github.com/pdecat/taimux/commit/c139477f3c845dd231a02240fc577a192c545420))

## [0.34.0](https://github.com/pdecat/taimux/compare/v0.33.1...v0.34.0) (2026-12-21)


### Features

* F8 pressed again on its plan restarts every session, not only the outdated ones ([fd96c11](https://github.com/pdecat/taimux/commit/fd96c11deb6f267a6d8f62f454bab5123b7f7c5e))

## [0.33.1](https://github.com/pdecat/taimux/compare/v0.33.0...v0.33.1) (2026-12-18)


### Bug fixes

* a host reached over Tailscale SSH lists its sessions again ([da1ad3f](https://github.com/pdecat/taimux/commit/da1ad3f6034ccb2558100e5a69b742ab536b2989))
* a host reached without XDG_RUNTIME_DIR answers from its own index ([fb2ded3](https://github.com/pdecat/taimux/commit/fb2ded37893bd48eeda7f3c6bc837ddac560b6aa))

## [0.33.0](https://github.com/pdecat/taimux/compare/v0.32.0...v0.33.0) (2026-12-17)


### Features

* background sessions no pane shows get a Tab stop of their own ([d989ef9](https://github.com/pdecat/taimux/commit/d989ef9955a2767285fcd47b78df34a6c4e0be20))

## [0.32.0](https://github.com/pdecat/taimux/compare/v0.31.2...v0.32.0) (2026-12-17)


### Features

* F10 keeps only this machine's sessions on every list ([11d8137](https://github.com/pdecat/taimux/commit/11d8137275c4af240ea0b36c33739b0b1ff22870))

## [0.31.2](https://github.com/pdecat/taimux/compare/v0.31.1...v0.31.2) (2026-12-17)


### Bug fixes

* a pane tmux titled with the host name takes its conversation's title ([c95a199](https://github.com/pdecat/taimux/commit/c95a199c46c5894239f0f95f55d96d76fede15dd))

## [0.31.1](https://github.com/pdecat/taimux/compare/v0.31.0...v0.31.1) (2026-12-16)


### Bug fixes

* an agent view pane is dated by the session on its screen ([0804ff0](https://github.com/pdecat/taimux/commit/0804ff0f1d9a290db3278b69f200cf5fa2544d03))

## [0.31.0](https://github.com/pdecat/taimux/compare/v0.30.0...v0.31.0) (2026-12-16)


### Features

* a pane with no session opens the picker on the newest one by date ([d3acc48](https://github.com/pdecat/taimux/commit/d3acc48178183ebdc51b4bc9d679e9c5733cbbce))

## [0.30.0](https://github.com/pdecat/taimux/compare/v0.29.0...v0.30.0) (2026-12-16)


### Features

* every list opens sorted by date, TAIMUX_BY_DATE=0 opts out ([09eb651](https://github.com/pdecat/taimux/commit/09eb65105b7d345fb8e268e3e64247ead17663b2))

## [0.29.0](https://github.com/pdecat/taimux/compare/v0.28.2...v0.29.0) (2026-12-15)


### Features

* every picker action has a function key, for a phone's key bar ([81d521b](https://github.com/pdecat/taimux/commit/81d521be6ce0e79c9bed201688cbad6bdbe86275))

## [0.28.2](https://github.com/pdecat/taimux/compare/v0.28.1...v0.28.2) (2026-12-14)


### Bug fixes

* a pane showing a background session is dated by that session ([4440167](https://github.com/pdecat/taimux/commit/44401674ed692dcbf386fa32f22fd613f4f0f836))

## [0.28.1](https://github.com/pdecat/taimux/compare/v0.28.0...v0.28.1) (2026-12-11)


### Bug fixes

* a claude attach pane is named after the session it shows, not its old pane map ([6ba5f2d](https://github.com/pdecat/taimux/commit/6ba5f2de97bed28c4e290d1f398ab664c61fdd13))

## [0.28.0](https://github.com/pdecat/taimux/compare/v0.27.3...v0.28.0) (2026-12-10)


### Features

* restart a pane whose own process is claude by respawning it ([9fdca41](https://github.com/pdecat/taimux/commit/9fdca41da1ec0f9e6b07dc58c277eeec73021041))


### Bug fixes

* a pane that closed with its session is reported lost on tmux 3.7 ([c113e30](https://github.com/pdecat/taimux/commit/c113e30dc858813ab9c00941af279f49a51003e3))

## [0.27.3](https://github.com/pdecat/taimux/compare/v0.27.2...v0.27.3) (2026-12-09)


### Bug fixes

* a restart no longer moves a session up the by-date list ([c89acd7](https://github.com/pdecat/taimux/commit/c89acd71a79e408033a13c49071f25f202af619f))

## [0.27.2](https://github.com/pdecat/taimux/compare/v0.27.1...v0.27.2) (2026-12-07)


### Bug fixes

* a remote jump moves the client in the ssh pane, not the host's own ([ffbe912](https://github.com/pdecat/taimux/commit/ffbe912999ef766e1f2ce154afcb2cf29099331e))

## [0.27.1](https://github.com/pdecat/taimux/compare/v0.27.0...v0.27.1) (2026-12-03)


### Bug fixes

* a row from another host brings the title its conversation recorded ([02eac50](https://github.com/pdecat/taimux/commit/02eac508c3f0bbc7b639b6792b26e3f5965baa11))

## [0.27.0](https://github.com/pdecat/taimux/compare/v0.26.0...v0.27.0) (2026-12-03)


### Features

* atuin's fork tree, host names, live panes and search in the picker ([ac13c7b](https://github.com/pdecat/taimux/commit/ac13c7bcace901b88ef1148048ac8b5636f34519))
* list other machines' sessions and hand off whole conversations through atuin ([c8827bb](https://github.com/pdecat/taimux/commit/c8827bb391159927c9c6cd7dfeaab4ccd4ec214d))
* offer the conversation's own agent in the ctrl-o menu ([854850c](https://github.com/pdecat/taimux/commit/854850c38ba52476ae7b37b1044fcd4b2f8bf90a))
* read this host's atuin id from `atuin info` ([420bdc1](https://github.com/pdecat/taimux/commit/420bdc18679c44edc2743263263f6030c9df4795))
* restart --include-current, and never close a pane whose own process is claude ([#21](https://github.com/pdecat/taimux/issues/21)) ([6c635f0](https://github.com/pdecat/taimux/commit/6c635f02dbb4174f563bc5a7bfb7c200d0ef2ae4))


### Bug fixes

* a copy here that atuin went on past gives way to atuin's row ([ef58a95](https://github.com/pdecat/taimux/commit/ef58a9569c2a5bdeb23a74a0a31268b60bfc8cf5))
* a pane parked before its first prompt restarts again ([934e2e6](https://github.com/pdecat/taimux/commit/934e2e66d54302be5a9480c096fb9d2bc504c84c))


### Performance

* keep atuin threads' turns and prose, and skip the mise shim ([507250f](https://github.com/pdecat/taimux/commit/507250fe7424f74afb16a29868334ba467635c95))

## [0.26.0](https://github.com/pdecat/taimux/compare/v0.25.0...v0.26.0) (2026-12-02)


### Features

* an every-pane stop in the picker, other hosts' panes included ([ec60e10](https://github.com/pdecat/taimux/commit/ec60e105f54504c6e3fc158ee36d7dc5489cdca9))


### Bug fixes

* remote content search fetches other hosts' indexes again ([56a5d4f](https://github.com/pdecat/taimux/commit/56a5d4f1becbd955622b3bd5e7cff3d6905465e9))

## [0.25.0](https://github.com/pdecat/taimux/compare/v0.24.0...v0.25.0) (2026-12-01)


### Features

* ctrl-x restarts a session running in the background ([9b24594](https://github.com/pdecat/taimux/commit/9b245943e7a1f94cb2166a6745da8282a2879c3a))
* F8 respawns background sessions no pane shows ([b018989](https://github.com/pdecat/taimux/commit/b0189890fed59f05e4407579ee4ff7f16c47aa48))

## [0.24.0](https://github.com/pdecat/taimux/compare/v0.23.1...v0.24.0) (2026-11-09)


### Features

* a restarted session keeps the permission mode it is in ([4a8fa4d](https://github.com/pdecat/taimux/commit/4a8fa4d87bb2719c78c28839e950882e6304ff61))
* the working list takes the sessions running background work ([8fefecd](https://github.com/pdecat/taimux/commit/8fefecd1d97291ead34ec663fef46aaec41117a8))

## [0.23.1](https://github.com/pdecat/taimux/compare/v0.23.0...v0.23.1) (2026-10-30)


### Bug fixes

* draw a remote row's preview without waiting on its ssh ([f1bf255](https://github.com/pdecat/taimux/commit/f1bf25536c1c565122c4b44d3b7ac86c03ac8061))

## [0.23.0](https://github.com/pdecat/taimux/compare/v0.22.0...v0.23.0) (2026-10-16)


### Features

* ctrl-s sorts every list by date ([8294cfa](https://github.com/pdecat/taimux/commit/8294cfada5e3260dcbbf7a6f0a02b171d426102d))

## [0.22.0](https://github.com/pdecat/taimux/compare/v0.21.2...v0.22.0) (2026-10-14)


### Features

* Tab stops on the sessions running background work ([05ec85c](https://github.com/pdecat/taimux/commit/05ec85cf2d125595d4099a243f052247aaa38b34))

## [0.21.2](https://github.com/pdecat/taimux/compare/v0.21.1...v0.21.2) (2026-10-14)


### Bug fixes

* an attached pane reports the version its background worker runs ([539794c](https://github.com/pdecat/taimux/commit/539794c60e5388e37554a978012a6b02b5d44cfe))

## [0.21.1](https://github.com/pdecat/taimux/compare/v0.21.0...v0.21.1) (2026-10-07)


### Bug fixes

* a restarting row holds its place in every list ([3732aec](https://github.com/pdecat/taimux/commit/3732aecd1566ef5684c85309fb6631bf2381cb2e))

## [0.21.0](https://github.com/pdecat/taimux/compare/v0.20.0...v0.21.0) (2026-10-03)


### Features

* rows read what Claude Code says each session is doing ([7bdcddd](https://github.com/pdecat/taimux/commit/7bdcddd6fae069bbcb34958b60be25e1f7b6f38e))


### Bug fixes

* restart leaves a pane whose conversation moved to the background ([8b90ae8](https://github.com/pdecat/taimux/commit/8b90ae89a1b26219338a2b16c55e0fbd2feb79eb))

## [0.20.0](https://github.com/pdecat/taimux/compare/v0.19.0...v0.20.0) (2026-10-01)


### Features

* an empty past list points at the live sessions a query matches ([c2a5510](https://github.com/pdecat/taimux/commit/c2a551048db325f0a3cea7b0df5f7a446d429418))

## [0.19.0](https://github.com/pdecat/taimux/compare/v0.18.0...v0.19.0) (2026-09-25)


### Features

* every list searches what was said from the start ([ad261c6](https://github.com/pdecat/taimux/commit/ad261c675fd5951f31548d3d9b70ab22550212b4))
* the past list searches what was said from the start ([629c5f5](https://github.com/pdecat/taimux/commit/629c5f50fe75357f41a818f4d6ebfa4f711890c7))


### Bug fixes

* a turn that left shells running reads idle, and restart still spares it ([9fd2588](https://github.com/pdecat/taimux/commit/9fd2588d627fa676e6e2c826b4c5d60027e53dff))

## [0.18.0](https://github.com/pdecat/taimux/compare/v0.17.0...v0.18.0) (2026-09-24)


### Features

* ctrl-s sorts idle sessions by their last message ([88d7eb1](https://github.com/pdecat/taimux/commit/88d7eb1f9d6465af0e1226ec4df7f29d19595a57))
* ctrl-s sorts past sessions by date ([277536d](https://github.com/pdecat/taimux/commit/277536d0935248f157a72ae28191ff3c3ac0ea87))


### Bug fixes

* a daemon left running by an earlier build is sent away ([51ca605](https://github.com/pdecat/taimux/commit/51ca6056bc93f59e32b384badaacedb814e099e8))
* a scan that lands after Tab no longer rewrites the past list ([e72e58a](https://github.com/pdecat/taimux/commit/e72e58aa14e0cf78d44c3e614a1911b14cab9d64))

## [0.17.0](https://github.com/pdecat/taimux/compare/v0.16.0...v0.17.0) (2026-09-22)


### Features

* taimux state explains why a pane reads the way it does ([dcd4e49](https://github.com/pdecat/taimux/commit/dcd4e499aed221edc12c946935081338712c3cf8))


### Bug fixes

* the state follows interrupts, background work and hidden dialogs ([58e303f](https://github.com/pdecat/taimux/commit/58e303f5c82146485b212f05adfe6af89c1a0fbd))

## [0.16.0](https://github.com/pdecat/taimux/compare/v0.15.1...v0.16.0) (2026-09-21)


### Features

* a URL survives the tool call it was an argument to ([6e473f1](https://github.com/pdecat/taimux/commit/6e473f19d38fcdf6dcff337c1d67291852a7ec37))
* shift-tab walks the list ring backwards ([d5a64af](https://github.com/pdecat/taimux/commit/d5a64af1f2fb63852b9527d7e856ca9e136237b8))
* the picker ignores case, whichever side carries the capital ([54cadbb](https://github.com/pdecat/taimux/commit/54cadbbd9c2fb4c5159cd4c09042cd8e6b8a1e0b))

## [0.15.1](https://github.com/pdecat/taimux/compare/v0.15.0...v0.15.1) (2026-09-20)


### Bug fixes

* a pane too short to show a prompt box is read, not skipped ([62c8f01](https://github.com/pdecat/taimux/commit/62c8f0101780c2e93b94a462157248949a3dbe9a))

## [0.15.0](https://github.com/pdecat/taimux/compare/v0.14.0...v0.15.0) (2026-09-20)


### Features

* the picker starts its own daemon, the way atuin does ([854c91a](https://github.com/pdecat/taimux/commit/854c91a7a4161060b243af3934046ce0f110a5ab))

## [0.14.0](https://github.com/pdecat/taimux/compare/v0.13.0...v0.14.0) (2026-09-20)


### Features

* refresh the list once a second, not once every three ([ae6eb59](https://github.com/pdecat/taimux/commit/ae6eb5989370102d151c16d24ffccd3fa24cbd36))
* the picker asks a running daemon for its rows ([6ec5df4](https://github.com/pdecat/taimux/commit/6ec5df44b866c01201fa749beec4854e6e9aab08))

## [0.13.0](https://github.com/pdecat/taimux/compare/v0.12.0...v0.13.0) (2026-09-20)


### Features

* open on the nearest session when the pane has no agent ([ae79d04](https://github.com/pdecat/taimux/commit/ae79d043c467879730c18a3d2b3298cf7a6c7c14))

## [0.12.0](https://github.com/pdecat/taimux/compare/v0.11.1...v0.12.0) (2026-09-20)


### Features

* carry a conversation into a different agent ([afec72d](https://github.com/pdecat/taimux/commit/afec72d05b09521428d9d2c053fd5e8cea97ad2d))
* list every agent's past conversations, not just claude's ([27bf638](https://github.com/pdecat/taimux/commit/27bf6387de78eb9d44410e6feb49c227593e4a9c))


### Bug fixes

* **ci:** the musl build needs a C compiler now, and a cache that knows it ([b5b80e0](https://github.com/pdecat/taimux/commit/b5b80e04a3965e0cd3b0fe48cba40df204e96311))
* **just:** `ship` linked the launcher to itself and failed after landing ([c7cedd2](https://github.com/pdecat/taimux/commit/c7cedd27cd2177a13ea23162d223586e26c7b314))
* **rows:** a summary too long for the window took the table with it ([36126a2](https://github.com/pdecat/taimux/commit/36126a27612ab382620db8be7925ed493ac5d127))


### Performance

* read a JSON string in one pass, not three over the line ([1752187](https://github.com/pdecat/taimux/commit/17521876266f4055f4545b9d13430f55e4cd1f14))
* read the SQLite stores with rusqlite, not turso ([e87c094](https://github.com/pdecat/taimux/commit/e87c094b1bd83bc1844f8fd5e6a11937201165f9))

## [0.11.1](https://github.com/pdecat/taimux/compare/v0.11.0...v0.11.1) (2026-09-17)


### Bug fixes

* a question whose own footer wrapped read as working ([af29254](https://github.com/pdecat/taimux/commit/af2925476183e535dcde1ff0afd813f19f5d3904))
* a session idle at the prompt no longer reads as working ([9e7a282](https://github.com/pdecat/taimux/commit/9e7a282e4374fcf4e70dde728a1c8a17448eee55))
* two guards that were not guarding, found by the same CI run ([6691eb3](https://github.com/pdecat/taimux/commit/6691eb34665c97c9e3fc192b42174bce6f644afe))

## [0.11.0](https://github.com/pdecat/taimux/compare/v0.10.0...v0.11.0) (2026-09-15)


### Features

* report a turn from its tool calls, not just its boundaries ([ee72a99](https://github.com/pdecat/taimux/commit/ee72a9912e1b589625a0b3f1a01ec6e50d14133f))


### Bug fixes

* a working screen overrules a stale hook `idle` ([c0804e2](https://github.com/pdecat/taimux/commit/c0804e2bdd1481fa6dd42683160eeafb43c62ef5))
* **ci:** keep the workspace dependency versions in step with a release ([cbc5841](https://github.com/pdecat/taimux/commit/cbc5841fe7db2ba174c82709c0b463338f995277))

## [0.10.0](https://github.com/pdecat/taimux/compare/v0.9.0...v0.10.0) (2026-09-11)


### Features

* taimux, a picker for the AI coding-agent sessions in your tmux ([a3c73bf](https://github.com/pdecat/taimux/commit/a3c73bf9b9e97da50b6e8af64876b415dadf4688))

## Changelog

This repository starts at 0.9.0. That is not a typo and not a squashed
history: taimux was called jumpmux for its first two and a half months, and
that era lives in a separate, private archive rather than here. The version
continues rather than restarting because the binary was already deployed at
0.9.0 and a host should never watch its version go backwards.

Releases from here on are cut by
[release-please](https://github.com/googleapis/release-please) from the commit
messages, and land below.
