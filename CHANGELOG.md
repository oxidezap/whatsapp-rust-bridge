# Changelog

## [0.29.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.28.3...v0.29.0) (2026-12-20)


### Features

* **business:** expose completeness-gated assignment reads ([#220](https://github.com/oxidezap/whatsapp-rust-bridge/issues/220)) ([9afc3de](https://github.com/oxidezap/whatsapp-rust-bridge/commit/9afc3de84207e1e507f7ffa92ac8e4fc468a7c23))
* **chat-theme:** expose shared theme operations ([#221](https://github.com/oxidezap/whatsapp-rust-bridge/issues/221)) ([3eb0f48](https://github.com/oxidezap/whatsapp-rust-bridge/commit/3eb0f48f4ccf0f73e62bafd28489386f6dfa7b77))
* **codec:** expose binary node encode and decode ([#222](https://github.com/oxidezap/whatsapp-rust-bridge/issues/222)) ([b62dc04](https://github.com/oxidezap/whatsapp-rust-bridge/commit/b62dc04211faad88f41688a41c1a5eb642c75d8e))
* expose business chat assignment writes ([#219](https://github.com/oxidezap/whatsapp-rust-bridge/issues/219)) ([8798229](https://github.com/oxidezap/whatsapp-rust-bridge/commit/8798229c89c12dacb49e9077705cbe1e20e0f471))
* expose business directory reads ([#218](https://github.com/oxidezap/whatsapp-rust-bridge/issues/218)) ([e83e624](https://github.com/oxidezap/whatsapp-rust-bridge/commit/e83e6249cd864e7f698f59a8c064f2c94e26b9d3))
* expose scheduled message send and unschedule ([#215](https://github.com/oxidezap/whatsapp-rust-bridge/issues/215)) ([fc54571](https://github.com/oxidezap/whatsapp-rust-bridge/commit/fc545715f7c733706d194d49c2d0538263a58c46))
* expose sticker pack media types and reusable upload keys ([#217](https://github.com/oxidezap/whatsapp-rust-bridge/issues/217)) ([bfd0372](https://github.com/oxidezap/whatsapp-rust-bridge/commit/bfd0372b8eff7c144caebc887da7213037352747))


### Bug Fixes

* **cache:** preserve fractional-second TTLs instead of truncating ([#223](https://github.com/oxidezap/whatsapp-rust-bridge/issues/223)) ([5f314b0](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5f314b06eb2cc4ba7cc67e0d813ba66345568a38))

## [0.28.3](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.28.2...v0.28.3) (2026-12-19)


### Bug Fixes

* **deps:** update whatsapp-rust to 7e29927 and bump dependency groups ([#212](https://github.com/oxidezap/whatsapp-rust-bridge/issues/212)) ([19bcf4e](https://github.com/oxidezap/whatsapp-rust-bridge/commit/19bcf4eb702f0dbee45efa9a06afa72d4b01160f))
* **deps:** update whatsapp-rust to f8ec5acd and align bridge event types ([#207](https://github.com/oxidezap/whatsapp-rust-bridge/issues/207)) ([84ff709](https://github.com/oxidezap/whatsapp-rust-bridge/commit/84ff709156220193b23b2ac013d45fb2e36a7c94))

## [0.28.2](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.28.1...v0.28.2) (2026-12-08)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for the ADV bootstrap fix ([#205](https://github.com/oxidezap/whatsapp-rust-bridge/issues/205)) ([e6469b3](https://github.com/oxidezap/whatsapp-rust-bridge/commit/e6469b3655e1009b41ad9d5ebc7d54225d853108))

## [0.28.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.28.0...v0.28.1) (2026-12-08)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for richer call events ([#202](https://github.com/oxidezap/whatsapp-rust-bridge/issues/202)) ([6da397d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/6da397d76c901f2c54eceba58157e0fa482cd808))

## [0.28.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.27.1...v0.28.0) (2026-12-04)


### Features

* let the host own its presence through ClientPolicies.presencePolicy ([#197](https://github.com/oxidezap/whatsapp-rust-bridge/issues/197)) ([99fc78c](https://github.com/oxidezap/whatsapp-rust-bridge/commit/99fc78cf37185ccdf845ca94d1c5c3afefc4798f))


### Bug Fixes

* **deps:** bump whatsapp-rust pin to d1e0791 ([#199](https://github.com/oxidezap/whatsapp-rust-bridge/issues/199)) ([f409e6a](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f409e6a79974e66cb3aa34c9b28c34d196ff700a))

## [0.27.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.27.0...v0.27.1) (2026-11-30)


### Bug Fixes

* **proto:** retain SDK app-state fields in JavaScript ([#195](https://github.com/oxidezap/whatsapp-rust-bridge/issues/195)) ([364bd57](https://github.com/oxidezap/whatsapp-rust-bridge/commit/364bd570e35eac077f766eea4e150029790a3286))

## [0.27.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.9...v0.27.0) (2026-11-30)


### ⚠ BREAKING CHANGES

* **deps:** bump whatsapp-rust pin for atomic snapshots ([#194](https://github.com/oxidezap/whatsapp-rust-bridge/issues/194))

### Bug Fixes

* **deps:** adopt the zero protobuf runtime ([#190](https://github.com/oxidezap/whatsapp-rust-bridge/issues/190)) ([8cbfa65](https://github.com/oxidezap/whatsapp-rust-bridge/commit/8cbfa653c6bdf1654fc0d7b55f2a798a4517ea84))
* **deps:** bump whatsapp-rust pin for atomic snapshots ([#194](https://github.com/oxidezap/whatsapp-rust-bridge/issues/194)) ([171ee84](https://github.com/oxidezap/whatsapp-rust-bridge/commit/171ee848b451834982560cf2064e206f15ac19ae))

## [0.26.9](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.8...v0.26.9) (2026-11-26)


### Bug Fixes

* adapt bridge to the project-owned protobuf API ([#188](https://github.com/oxidezap/whatsapp-rust-bridge/issues/188)) ([6664d02](https://github.com/oxidezap/whatsapp-rust-bridge/commit/6664d02101e92dbbfa683b6d2ca135374985a7b2))
* **deps:** adapt to SDK Unix timestamps ([#176](https://github.com/oxidezap/whatsapp-rust-bridge/issues/176)) ([542f2f0](https://github.com/oxidezap/whatsapp-rust-bridge/commit/542f2f093b67c706dd1e0296e87b7bb6dfef2758))
* **transport:** cap queued WASM ingress bytes ([#179](https://github.com/oxidezap/whatsapp-rust-bridge/issues/179)) ([67fd421](https://github.com/oxidezap/whatsapp-rust-bridge/commit/67fd4216948cb1406b3e472d5ff09e0b5d830e1b))


### Performance

* **proto:** reuse Node UTF-8 views for larger messages ([#181](https://github.com/oxidezap/whatsapp-rust-bridge/issues/181)) ([f0d5c9f](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f0d5c9feca84c88c32a972441324a30e531998af))
* **proto:** reuse scrubbed protobuf writer scratch on Node ([#180](https://github.com/oxidezap/whatsapp-rust-bridge/issues/180)) ([9b5ff4d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/9b5ff4daf7164a632a37c9715df2312a374f7297))
* **storage:** batch bridge backend reads ([#177](https://github.com/oxidezap/whatsapp-rust-bridge/issues/177)) ([f04612d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f04612d407ed86d3b22e6f3a762b3373b4073531))
* **transport:** allocate ingress slots on demand ([#182](https://github.com/oxidezap/whatsapp-rust-bridge/issues/182)) ([3840823](https://github.com/oxidezap/whatsapp-rust-bridge/commit/3840823da01f86425bb9fddd4daf248ef9b5f407))

## [0.26.8](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.7...v0.26.8) (2026-11-14)


### Bug Fixes

* **deps:** adopt Rust 1.100 stable and scope UUID to stickers ([#169](https://github.com/oxidezap/whatsapp-rust-bridge/issues/169)) ([ac89b63](https://github.com/oxidezap/whatsapp-rust-bridge/commit/ac89b632381e3c3b028223202cbf045eb549eddd))
* **deps:** bump whatsapp-rust pin for group sync and history fixes ([#173](https://github.com/oxidezap/whatsapp-rust-bridge/issues/173)) ([890af43](https://github.com/oxidezap/whatsapp-rust-bridge/commit/890af43b11ae945e6dbd8e7566268f5ad171f6da))
* **deps:** bump whatsapp-rust pin for Signal and crypto updates ([#171](https://github.com/oxidezap/whatsapp-rust-bridge/issues/171)) ([9bc96a6](https://github.com/oxidezap/whatsapp-rust-bridge/commit/9bc96a63d96889c8bcdc6f6eec786b14c13d1eea))

## [0.26.7](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.6...v0.26.7) (2026-11-12)


### Bug Fixes

* **deps:** update whatsapp-rust within existing size budget ([#167](https://github.com/oxidezap/whatsapp-rust-bridge/issues/167)) ([0938ac5](https://github.com/oxidezap/whatsapp-rust-bridge/commit/0938ac585bedef3b7b70c6f0ca9e55e34c5a53c3))

## [0.26.6](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.5...v0.26.6) (2026-11-08)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for ADV recovery and storage enumeration ([#163](https://github.com/oxidezap/whatsapp-rust-bridge/issues/163)) ([c9e1f9c](https://github.com/oxidezap/whatsapp-rust-bridge/commit/c9e1f9cb635a46e93b15fe6090beed895783c43a))

## [0.26.5](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.4...v0.26.5) (2026-11-07)


### Bug Fixes

* **signal:** update core and configure static media hosts ([#161](https://github.com/oxidezap/whatsapp-rust-bridge/issues/161)) ([318ab5a](https://github.com/oxidezap/whatsapp-rust-bridge/commit/318ab5a5e76cc16aa47d3249efe1b92eb708217a))

## [0.26.4](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.3...v0.26.4) (2026-11-01)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for latest protocol snapshot ([#158](https://github.com/oxidezap/whatsapp-rust-bridge/issues/158)) ([854e834](https://github.com/oxidezap/whatsapp-rust-bridge/commit/854e8345c46a449ce20c4482fe0918d06ba1b481))

## [0.26.3](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.2...v0.26.3) (2026-10-31)


### Bug Fixes

* **lifecycle:** generate owned and cancellable async client operations ([#156](https://github.com/oxidezap/whatsapp-rust-bridge/issues/156)) ([c1fcf9a](https://github.com/oxidezap/whatsapp-rust-bridge/commit/c1fcf9a4601afd7b850b8f33df73fe6d1ba7051e))

## [0.26.2](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.1...v0.26.2) (2026-10-31)


### Bug Fixes

* **deps:** update dependencies and toolchains to latest stable ([#154](https://github.com/oxidezap/whatsapp-rust-bridge/issues/154)) ([6425d45](https://github.com/oxidezap/whatsapp-rust-bridge/commit/6425d45fff28211061f22c61b2a65365217bde55))

## [0.26.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.26.0...v0.26.1) (2026-10-16)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for media budgets and local runtimes ([#149](https://github.com/oxidezap/whatsapp-rust-bridge/issues/149)) ([b933c2a](https://github.com/oxidezap/whatsapp-rust-bridge/commit/b933c2a5f8203c7e47122d4b2da0519aadddfc2e))

## [0.26.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.25.0...v0.26.0) (2026-10-14)


### ⚠ BREAKING CHANGES

* **deps:** bump whatsapp-rust pin for durable capture and typed media requests ([#148](https://github.com/oxidezap/whatsapp-rust-bridge/issues/148))

### Features

* generate typed bridge operations and boundary contracts ([#146](https://github.com/oxidezap/whatsapp-rust-bridge/issues/146)) ([bb45c37](https://github.com/oxidezap/whatsapp-rust-bridge/commit/bb45c37e88b29a3eef432f76713ef176e2404b1e))


### Bug Fixes

* **deps:** bump whatsapp-rust pin for durable capture and typed media requests ([#148](https://github.com/oxidezap/whatsapp-rust-bridge/issues/148)) ([a75d376](https://github.com/oxidezap/whatsapp-rust-bridge/commit/a75d3768d87969c0a5eb61e80014d5ac5d6b8193))
* **release:** publish GitHub releases after verified npm artifacts ([#141](https://github.com/oxidezap/whatsapp-rust-bridge/issues/141)) ([d874030](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d874030f3917117860d7d9cbee0ce000658edb20))
* **release:** wait for npm registry processing ([#142](https://github.com/oxidezap/whatsapp-rust-bridge/issues/142)) ([4e40614](https://github.com/oxidezap/whatsapp-rust-bridge/commit/4e406146e5a9f392f50c0556dd5caa5f472e92d8))

## [0.25.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.24.1...v0.25.0) (2026-10-04)


### ⚠ BREAKING CHANGES

* **deps:** bump whatsapp-rust pin through SKDM/PDO retry deduplication ([#139](https://github.com/oxidezap/whatsapp-rust-bridge/issues/139))

### Bug Fixes

* **deps:** bump whatsapp-rust pin through SKDM/PDO retry deduplication ([#139](https://github.com/oxidezap/whatsapp-rust-bridge/issues/139)) ([ec4a0eb](https://github.com/oxidezap/whatsapp-rust-bridge/commit/ec4a0eb499d8accf3f1a64e0cc4757ab8c0a97e3))

## [0.24.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.24.0...v0.24.1) (2026-09-23)


### Bug Fixes

* declare protobuf wire type dependency ([#135](https://github.com/oxidezap/whatsapp-rust-bridge/issues/135)) ([2a20541](https://github.com/oxidezap/whatsapp-rust-bridge/commit/2a205410259e4a55ca78e0a135e9df73e185914c))

## [0.24.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.23.1...v0.24.0) (2026-09-21)


### Features

* **crypto:** expose provider-routed sync primitives ([#130](https://github.com/oxidezap/whatsapp-rust-bridge/issues/130)) ([6fbed58](https://github.com/oxidezap/whatsapp-rust-bridge/commit/6fbed58b31ef1b08d9f07c6edbf3497aace6eabe))

## [0.23.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.23.0...v0.23.1) (2026-09-20)


### Bug Fixes

* serialize client teardown and make free passive ([#128](https://github.com/oxidezap/whatsapp-rust-bridge/issues/128)) ([cf378e4](https://github.com/oxidezap/whatsapp-rust-bridge/commit/cf378e4a051e68573e4cf37db66e834d8297ef8c))

## [0.23.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.22.1...v0.23.0) (2026-09-19)


### Features

* add host-loaded entrypoint sharing one bridge implementation ([#127](https://github.com/oxidezap/whatsapp-rust-bridge/issues/127)) ([7c67e80](https://github.com/oxidezap/whatsapp-rust-bridge/commit/7c67e808b4ea155063023a2a27db20469c38edb1))


### Bug Fixes

* canonicalize zero-length packed repeated fields to absent ([#124](https://github.com/oxidezap/whatsapp-rust-bridge/issues/124)) ([82bb5e4](https://github.com/oxidezap/whatsapp-rust-bridge/commit/82bb5e426f8348bb00e920e0d1a655833b0a5216))
* **deps:** bump whatsapp-rust pin for voip control-plane split and cache-memory fixes ([#126](https://github.com/oxidezap/whatsapp-rust-bridge/issues/126)) ([49419a7](https://github.com/oxidezap/whatsapp-rust-bridge/commit/49419a7164adde5c7cb748dcde5df9abf63e63c9))

## [0.22.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.22.0...v0.22.1) (2026-09-17)


### Bug Fixes

* **deps:** bump whatsapp-rust pin onto core main for chat lock and profile-picture changes ([#122](https://github.com/oxidezap/whatsapp-rust-bridge/issues/122)) ([4b55ad4](https://github.com/oxidezap/whatsapp-rust-bridge/commit/4b55ad47da76c5216bd7f7c1b9c6d54b5a650026))

## [0.22.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.21.4...v0.22.0) (2026-09-13)


### Features

* **history:** add history sync admission policy ([#118](https://github.com/oxidezap/whatsapp-rust-bridge/issues/118)) ([7b79255](https://github.com/oxidezap/whatsapp-rust-bridge/commit/7b792559767d00c2fed1ce6de872a85d8554b639))

## [0.21.4](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.21.3...v0.21.4) (2026-09-09)


### Bug Fixes

* **deps:** move @bufbuild/protobuf to devDependencies ([#113](https://github.com/oxidezap/whatsapp-rust-bridge/issues/113)) ([f29da28](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f29da287c88aa62a67ff99d8e53211ab1009bf27))

## [0.21.3](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.21.2...v0.21.3) (2026-09-09)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for message retry dedup and memory perf ([#110](https://github.com/oxidezap/whatsapp-rust-bridge/issues/110)) ([037cedf](https://github.com/oxidezap/whatsapp-rust-bridge/commit/037cedf71e1cf0d0aaf9df8291529b62ea0c1513))

## [0.21.2](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.21.1...v0.21.2) (2026-09-08)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for group send resync and TLS reuse ([#108](https://github.com/oxidezap/whatsapp-rust-bridge/issues/108)) ([000c889](https://github.com/oxidezap/whatsapp-rust-bridge/commit/000c889daa4112f6d9a859d5e6aad41cc1b57b3a))

## [0.21.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.21.0...v0.21.1) (2026-09-07)


### Bug Fixes

* **deps:** bump whatsapp-rust pin for bare join success ([#105](https://github.com/oxidezap/whatsapp-rust-bridge/issues/105)) ([bcbf885](https://github.com/oxidezap/whatsapp-rust-bridge/commit/bcbf885f707a2c275228f3ec7bfefa18f87f297b))

## [0.21.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.20.0...v0.21.0) (2026-09-05)


### Features

* configure Noise certificate verification per client ([#97](https://github.com/oxidezap/whatsapp-rust-bridge/issues/97)) ([110d966](https://github.com/oxidezap/whatsapp-rust-bridge/commit/110d966fc96afcef39d72e1292078c89eb45d62d))


### Bug Fixes

* **bridge:** device record authority over legacy account sidecar ([#99](https://github.com/oxidezap/whatsapp-rust-bridge/issues/99)) ([77a3400](https://github.com/oxidezap/whatsapp-rust-bridge/commit/77a3400a8508ce7dedfeac925c14a7074e93b543))
* **types:** restore the installed package type contract ([#98](https://github.com/oxidezap/whatsapp-rust-bridge/issues/98)) ([f45f565](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f45f565af7888a1c017b8d647df19cd110bc2cb5))

## [0.20.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.19.0...v0.20.0) (2026-09-04)


### ⚠ BREAKING CHANGES

* **deps:** update whatsapp-rust 9be10573 to 0aa87c64 ([#96](https://github.com/oxidezap/whatsapp-rust-bridge/issues/96))

### Features

* carry the core's username surface across the boundary ([#89](https://github.com/oxidezap/whatsapp-rust-bridge/issues/89)) ([dfb4fff](https://github.com/oxidezap/whatsapp-rust-bridge/commit/dfb4fffd5713c2362fd260ab25a14ecc275069bd))


### Bug Fixes

* **deps:** update whatsapp-rust 9be10573 to 0aa87c64 ([#96](https://github.com/oxidezap/whatsapp-rust-bridge/issues/96)) ([3d27f19](https://github.com/oxidezap/whatsapp-rust-bridge/commit/3d27f19fc3aa184bfc5926d41c7327ca56a379a0))


### Refactors

* **tsify:** migrate wasm boundary types off deprecated into/from_wasm_abi to new pattern ([#95](https://github.com/oxidezap/whatsapp-rust-bridge/issues/95)) ([b9680bf](https://github.com/oxidezap/whatsapp-rust-bridge/commit/b9680bfeeaa5db5109188d2e68e7ca9c8423eac2))

## [0.19.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.18.0...v0.19.0) (2026-08-27)


### ⚠ BREAKING CHANGES

* **deps:** update whatsapp-rust so a resent message reaches the host once ([#86](https://github.com/oxidezap/whatsapp-rust-bridge/issues/86))

### Bug Fixes

* **deps:** update whatsapp-rust so a resent message reaches the host once ([#86](https://github.com/oxidezap/whatsapp-rust-bridge/issues/86)) ([079d56d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/079d56d422781bb8121fb505d59783615dae1ef5))

## [0.18.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.17.0...v0.18.0) (2026-08-21)


### ⚠ BREAKING CHANGES

* **deps:** take the 2.3000.1045368834 spec bundle, and name the core's inline byte types ([#84](https://github.com/oxidezap/whatsapp-rust-bridge/issues/84))

### Features

* **deps:** take the 2.3000.1045368834 spec bundle, and name the core's inline byte types ([#84](https://github.com/oxidezap/whatsapp-rust-bridge/issues/84)) ([ddf084b](https://github.com/oxidezap/whatsapp-rust-bridge/commit/ddf084b0d8a88dbd652973b4b18ecd45e0e8100f))


### Performance

* **core:** eliminate intermediate batch allocations and optimize wire decode ([#82](https://github.com/oxidezap/whatsapp-rust-bridge/issues/82)) ([a8f2766](https://github.com/oxidezap/whatsapp-rust-bridge/commit/a8f2766ebd455b0e0093f1a8931e5cda0662345f))

## [0.17.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.16.0...v0.17.0) (2026-08-21)


### ⚠ BREAKING CHANGES

* **client:** hold a call through a reconnect instead of refusing it ([#76](https://github.com/oxidezap/whatsapp-rust-bridge/issues/76))

### Features

* **client:** hold a call through a reconnect instead of refusing it ([#76](https://github.com/oxidezap/whatsapp-rust-bridge/issues/76)) ([9bfd7ee](https://github.com/oxidezap/whatsapp-rust-bridge/commit/9bfd7ee24fbcf0ccacb1f9659b3ae699a279752a))
* **client:** let a host withdraw the calls waiting out a reconnect ([#78](https://github.com/oxidezap/whatsapp-rust-bridge/issues/78)) ([d147cb9](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d147cb975e1fd44504ab5d136a62847561f6f8a4))


### Bug Fixes

* **wire:** a receipt's id count outgrew the byte it was written in ([#75](https://github.com/oxidezap/whatsapp-rust-bridge/issues/75)) ([34d425c](https://github.com/oxidezap/whatsapp-rust-bridge/commit/34d425c510ec5c542ffa31640807e27c47c13445))

## [0.16.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.15.0...v0.16.0) (2026-08-19)


### ⚠ BREAKING CHANGES

* **deps:** update whatsapp-rust so a stranded group member is keyed again ([#73](https://github.com/oxidezap/whatsapp-rust-bridge/issues/73))

### Bug Fixes

* **deps:** update whatsapp-rust so a stranded group member is keyed again ([#73](https://github.com/oxidezap/whatsapp-rust-bridge/issues/73)) ([c2e5d33](https://github.com/oxidezap/whatsapp-rust-bridge/commit/c2e5d33e95c1922cc7762ecadeb779ee2e72a307))

## [0.15.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.14.0...v0.15.0) (2026-08-18)


### Features

* **messaging:** let an edit carry a caller-supplied stanza id ([#70](https://github.com/oxidezap/whatsapp-rust-bridge/issues/70)) ([4f4ba2e](https://github.com/oxidezap/whatsapp-rust-bridge/commit/4f4ba2e4e92011b5943f2e90f24ef2df23c5bd70))

## [0.14.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.13.0...v0.14.0) (2026-08-17)


### ⚠ BREAKING CHANGES

* **deps:** a message's envelope type and mediatype cross typed, and a build retirement deadline becomes an event ([#67](https://github.com/oxidezap/whatsapp-rust-bridge/issues/67))

### Features

* **deps:** a message's envelope type and mediatype cross typed, and a build retirement deadline becomes an event ([#67](https://github.com/oxidezap/whatsapp-rust-bridge/issues/67)) ([7df72f8](https://github.com/oxidezap/whatsapp-rust-bridge/commit/7df72f8e2e104954829d5d4879e0d91e967b8b83))
* **errors:** carry the server's retry delay on a rejection ([#66](https://github.com/oxidezap/whatsapp-rust-bridge/issues/66)) ([e95d64c](https://github.com/oxidezap/whatsapp-rust-bridge/commit/e95d64c371f42d08009b187c207ead1f9edabca9))

## [0.13.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.12.0...v0.13.0) (2026-08-14)


### ⚠ BREAKING CHANGES

* **deps:** update whatsapp-rust so a stranded participant recovers, and report a send that reached nobody ([#64](https://github.com/oxidezap/whatsapp-rust-bridge/issues/64))

### Bug Fixes

* **deps:** update whatsapp-rust so a stranded participant recovers, and report a send that reached nobody ([#64](https://github.com/oxidezap/whatsapp-rust-bridge/issues/64)) ([472e6d8](https://github.com/oxidezap/whatsapp-rust-bridge/commit/472e6d80acf45d7e63e2f34f19ad64522a6ed571))

## [0.12.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.11.0...v0.12.0) (2026-08-13)


### ⚠ BREAKING CHANGES

* **wire:** hold the message string table across batches, as the receipt one does ([#58](https://github.com/oxidezap/whatsapp-rust-bridge/issues/58))

### Bug Fixes

* **wire:** read the packed string region in the unit the wire writes ([#57](https://github.com/oxidezap/whatsapp-rust-bridge/issues/57)) ([c1c0fb0](https://github.com/oxidezap/whatsapp-rust-bridge/commit/c1c0fb081d895d818a88ecaca0a39b2f0ef89d5e))


### Performance

* let a source build drop the domains it does not use ([#62](https://github.com/oxidezap/whatsapp-rust-bridge/issues/62)) ([a7aabec](https://github.com/oxidezap/whatsapp-rust-bridge/commit/a7aabec500c02af4b012a1ce36080d490fec6a31))
* **proto:** measure what the 657 generated codecs cost, and which fix pays ([#60](https://github.com/oxidezap/whatsapp-rust-bridge/issues/60)) ([5383497](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5383497a0abd5bd3faac551cc983333a6ebce636))
* pull the inlining lever [#61](https://github.com/oxidezap/whatsapp-rust-bridge/issues/61) measured, and take the core's msg_secrets bound ([#63](https://github.com/oxidezap/whatsapp-rust-bridge/issues/63)) ([80c36cc](https://github.com/oxidezap/whatsapp-rust-bridge/commit/80c36cc957dd28fdc01a77fd4c11a0b8ed1613b6))
* **wasm:** name the three functions that dominate V8's compile-zone peak, and price the one lever ([#61](https://github.com/oxidezap/whatsapp-rust-bridge/issues/61)) ([5d10541](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5d105418bf88e37e5372d7e5836287857a87c1b9))
* **wire:** hold the message string table across batches, as the receipt one does ([#58](https://github.com/oxidezap/whatsapp-rust-bridge/issues/58)) ([d5b6b38](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d5b6b38c5028fef53d0d5cdd7c262b89afe4d2ef))

## [0.11.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.10.0...v0.11.0) (2026-08-12)


### ⚠ BREAKING CHANGES

* **deps:** update whatsapp-rust so a caller's <biz> no longer duplicates the derived one ([#55](https://github.com/oxidezap/whatsapp-rust-bridge/issues/55))

### Bug Fixes

* **deps:** update whatsapp-rust so a caller's &lt;biz&gt; no longer duplicates the derived one ([#55](https://github.com/oxidezap/whatsapp-rust-bridge/issues/55)) ([7355996](https://github.com/oxidezap/whatsapp-rust-bridge/commit/7355996ab80348edf19d6fc2a25b30ac37de4434))

## [0.10.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.9.0...v0.10.0) (2026-08-12)


### ⚠ BREAKING CHANGES

* **events:** deliver the core events the bridge was dropping ([#54](https://github.com/oxidezap/whatsapp-rust-bridge/issues/54))
* **deps:** update whatsapp-rust so a degraded sync still announces the connection ([#51](https://github.com/oxidezap/whatsapp-rust-bridge/issues/51))

### Features

* **events:** deliver the core events the bridge was dropping ([#54](https://github.com/oxidezap/whatsapp-rust-bridge/issues/54)) ([2a27217](https://github.com/oxidezap/whatsapp-rust-bridge/commit/2a27217587292e044be7b5647d661e065090cd62))


### Bug Fixes

* **codegen:** point generated declarations at the proto types they name ([#52](https://github.com/oxidezap/whatsapp-rust-bridge/issues/52)) ([4f5eccd](https://github.com/oxidezap/whatsapp-rust-bridge/commit/4f5eccdbc9dee649da6b9770ccaccee9ec994c83))
* **deps:** update whatsapp-rust so a degraded sync still announces the connection ([#51](https://github.com/oxidezap/whatsapp-rust-bridge/issues/51)) ([5b2a9d0](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5b2a9d00c1b600972d92b6c2764e645fb17018de))

## [0.9.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.8.1...v0.9.0) (2026-08-11)


### ⚠ BREAKING CHANGES

* **proto:** agree on where a field ends and how deep a message goes ([#49](https://github.com/oxidezap/whatsapp-rust-bridge/issues/49))

### Bug Fixes

* **proto:** agree on where a field ends and how deep a message goes ([#49](https://github.com/oxidezap/whatsapp-rust-bridge/issues/49)) ([0bddd55](https://github.com/oxidezap/whatsapp-rust-bridge/commit/0bddd558eadb33806d493622abb9e940d5e16999))

## [0.8.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.8.0...v0.8.1) (2026-08-10)


### Features

* **build:** add a BoltFFI-generated WASM artifact alongside wasm-bindgen ([#33](https://github.com/oxidezap/whatsapp-rust-bridge/issues/33)) ([5ca9cf9](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5ca9cf94b8cc10888663de9a69eff9a897d058e9))


### Bug Fixes

* **proto:** read framed payloads the way the wire format defines them ([#44](https://github.com/oxidezap/whatsapp-rust-bridge/issues/44)) ([470d554](https://github.com/oxidezap/whatsapp-rust-bridge/commit/470d554ba23e007be0c0b26911bb49b00d8d74d1))


### Chores

* release 0.8.1 ([13e18f6](https://github.com/oxidezap/whatsapp-rust-bridge/commit/13e18f61d3975bb42eb438caa55f89ba2f4d02c8))

## [0.8.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.7.2...v0.8.0) (2026-08-10)


### ⚠ BREAKING CHANGES

* **proto:** decode 64-bit fields outside the safe range instead of failing the message ([#42](https://github.com/oxidezap/whatsapp-rust-bridge/issues/42))

### Bug Fixes

* **proto:** decide and document what the codec does with invalid UTF-8 ([#39](https://github.com/oxidezap/whatsapp-rust-bridge/issues/39)) ([41618fa](https://github.com/oxidezap/whatsapp-rust-bridge/commit/41618fa481d737c05e98c05595fa7f911e383768))
* **proto:** decode 64-bit fields outside the safe range instead of failing the message ([#42](https://github.com/oxidezap/whatsapp-rust-bridge/issues/42)) ([f12e8c9](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f12e8c932f916a96ae8e33264f8d72a3ad3679fe))
* **proto:** make the numeric input contract consistent and documented ([#38](https://github.com/oxidezap/whatsapp-rust-bridge/issues/38)) ([79ca1f2](https://github.com/oxidezap/whatsapp-rust-bridge/commit/79ca1f25afff12bb8774e1d0168358a55105e03a))

## [0.7.2](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.7.1...v0.7.2) (2026-08-10)


### Bug Fixes

* **codegen:** unwrap Cow so the Rust name stops reaching TypeScript ([d55964c](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d55964c3f68c34470e12a72b1dc80c9a4f890340))

## [0.7.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.7.0...v0.7.1) (2026-08-09)


### Bug Fixes

* **errors:** report a dropped connection as not-connected, not internal ([#34](https://github.com/oxidezap/whatsapp-rust-bridge/issues/34)) ([5c95d9b](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5c95d9b29ee0a9ab1d9eab8add66f80e99cb1e1e))

## [0.7.0](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.6.5...v0.7.0) (2026-08-08)


### Features

* **client:** expose app state label actions ([#21](https://github.com/oxidezap/whatsapp-rust-bridge/issues/21)) ([217a3f1](https://github.com/oxidezap/whatsapp-rust-bridge/commit/217a3f153f0d659ee33abb40948eab7c9b0f0e36))
* **client:** expose business catalog operations ([#24](https://github.com/oxidezap/whatsapp-rust-bridge/issues/24)) ([0bf06c4](https://github.com/oxidezap/whatsapp-rust-bridge/commit/0bf06c4aac9ee4b2922939b1a079e46f8d54e46d))
* **client:** expose lifecycle and server-side operations ([#20](https://github.com/oxidezap/whatsapp-rust-bridge/issues/20)) ([5a1742d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5a1742d07ec393a3a3741c8bd4625dc05a5b0c2c))
* **client:** expose the remaining newsletter operations ([#23](https://github.com/oxidezap/whatsapp-rust-bridge/issues/23)) ([c07f5d3](https://github.com/oxidezap/whatsapp-rust-bridge/commit/c07f5d39a4af5bf28c13c632aa1f51f682b89be6))


### Bug Fixes

* **client:** reject a mistyped parameter instead of escaping the caller ([#25](https://github.com/oxidezap/whatsapp-rust-bridge/issues/25)) ([090b079](https://github.com/oxidezap/whatsapp-rust-bridge/commit/090b0797761ec8e5b7ef188de712b73b66d7c2ff))
* **client:** reject a non-stream instead of losing the call ([#30](https://github.com/oxidezap/whatsapp-rust-bridge/issues/30)) ([d9aa0dc](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d9aa0dc985ee5534c6bfa81198eaa9cdc2cfe517))
* **client:** report a bad argument as invalid-argument, not internal ([#29](https://github.com/oxidezap/whatsapp-rust-bridge/issues/29)) ([be0e97d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/be0e97d45977f947664cf942f22abc18fd4f2b81))
* **client:** stop deriving public strings from Debug ([#28](https://github.com/oxidezap/whatsapp-rust-bridge/issues/28)) ([5af4af3](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5af4af3364de9ada7d76879cd46a4188b2b35230))


### Refactors

* **client:** split the exported surface into per-domain modules ([#26](https://github.com/oxidezap/whatsapp-rust-bridge/issues/26)) ([f89bbc6](https://github.com/oxidezap/whatsapp-rust-bridge/commit/f89bbc6993eeeaddbd6d8f8322396804dcfcea5f))

## [0.6.5](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.6.4...v0.6.5) (2026-08-07)


### Performance

* **bridge:** coalesce the batches a single message produces ([#17](https://github.com/oxidezap/whatsapp-rust-bridge/issues/17)) ([35ddbba](https://github.com/oxidezap/whatsapp-rust-bridge/commit/35ddbba276e642226ecb05fb001252082527ab3f))
* **bridge:** let a host opt into borrowing the batch buffer ([#16](https://github.com/oxidezap/whatsapp-rust-bridge/issues/16)) ([5f1a989](https://github.com/oxidezap/whatsapp-rust-bridge/commit/5f1a989e19bf41e9667b27e30f83a5ad17c16cd9))
* **bridge:** stop allocating per message on both sides of the boundary ([#13](https://github.com/oxidezap/whatsapp-rust-bridge/issues/13)) ([b1ce63e](https://github.com/oxidezap/whatsapp-rust-bridge/commit/b1ce63e486159bb4ef03e271095a33a6323b7e91))
* **deps:** compile curve25519 for speed instead of size ([#15](https://github.com/oxidezap/whatsapp-rust-bridge/issues/15)) ([18af7b2](https://github.com/oxidezap/whatsapp-rust-bridge/commit/18af7b205ae714dadf6b48296ada144bd2913429))

## [0.6.4](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.6.3...v0.6.4) (2026-08-07)


### Bug Fixes

* **codegen:** fail when the core sources are missing instead of emitting less ([#10](https://github.com/oxidezap/whatsapp-rust-bridge/issues/10)) ([7305764](https://github.com/oxidezap/whatsapp-rust-bridge/commit/7305764f360422ddecbae5e52afe01ace4bdf9c0))
* **deps:** take whatsapp-rust 0.7.0 from crates.io ([#12](https://github.com/oxidezap/whatsapp-rust-bridge/issues/12)) ([66c945d](https://github.com/oxidezap/whatsapp-rust-bridge/commit/66c945df0812b5c300e5a01521701210511c3b1f))

## [0.6.3](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.6.2...v0.6.3) (2026-08-07)


### Bug Fixes

* **ci:** correct the protoc pin, and build the package in CI ([c50c797](https://github.com/oxidezap/whatsapp-rust-bridge/commit/c50c7976e361cd3724a903dec44aa92f19042dbc))

## [0.6.2](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.6.1...v0.6.2) (2026-08-07)


### Bug Fixes

* **ci:** install protoc for the release build, and allow republishing a tag ([#4](https://github.com/oxidezap/whatsapp-rust-bridge/issues/4)) ([d6f5c44](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d6f5c445acb9cc56524764b5abc61c5aa8d1e6f9))

## [0.6.1](https://github.com/oxidezap/whatsapp-rust-bridge/compare/v0.6.0...v0.6.1) (2026-08-06)


### Bug Fixes

* **deps:** bump whatsapp-rust and correct two stale interop tests ([d01f0fa](https://github.com/oxidezap/whatsapp-rust-bridge/commit/d01f0fabaf92fdd6d36f83962b02fc8941d68c27))
* **deps:** bump whatsapp-rust and correct two stale interop tests ([61d8330](https://github.com/oxidezap/whatsapp-rust-bridge/commit/61d8330bc80c67ae9883dfd04edaaad7a2c3143c))
* **tests:** unbreak CI on main ([0c526d2](https://github.com/oxidezap/whatsapp-rust-bridge/commit/0c526d21c02616dcdbd4dcaf958fd582ef36e13a))
