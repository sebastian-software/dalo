# Changelog

## [2.3.0](https://github.com/sebastian-software/dalo/compare/dalo-v2.2.2...dalo-v2.3.0) (2026-12-22)


### Features

* **mcp:** verify logins and wait for their result ([61a9972](https://github.com/sebastian-software/dalo/commit/61a9972898a92c644e03d52449948041068133af)), closes [#1192](https://github.com/sebastian-software/dalo/issues/1192)


### Bug Fixes

* **mcp:** rank MCP source priorities like skill source priorities ([aa6a5f1](https://github.com/sebastian-software/dalo/commit/aa6a5f12c9ca7b7e1cc37cb4ff6332caeaa5109b)), closes [#1145](https://github.com/sebastian-software/dalo/issues/1145)

## [2.2.2](https://github.com/sebastian-software/dalo/compare/dalo-v2.2.1...dalo-v2.2.2) (2026-12-19)


### Bug Fixes

* **agent:** bind exact agent approvals to the reviewed package hash ([cd30e15](https://github.com/sebastian-software/dalo/commit/cd30e15bf82a675e808c52ac540c6e38aafabe33))
* **agent:** supersede stable-ID approvals and describe content-bound consent ([1fda769](https://github.com/sebastian-software/dalo/commit/1fda7692f10983735c0eb54d848c23d0fbb45f8b))

## [2.2.1](https://github.com/sebastian-software/dalo/compare/dalo-v2.2.0...dalo-v2.2.1) (2026-12-19)


### Bug Fixes

* **cli:** escape untrusted values in sync and status text output ([e1d07e5](https://github.com/sebastian-software/dalo/commit/e1d07e5d773778e462460663eba900f759ffc1e2))
* **instructions:** close the remaining shared-file gaps in global disable ([eb83537](https://github.com/sebastian-software/dalo/commit/eb8353743e278cb38c534f56a4ae8cff10014412))
* **instructions:** close the shared-binding gaps in adopt, unlink, and relink ([52dcf80](https://github.com/sebastian-software/dalo/commit/52dcf8060b3c32ea90969b4195472e454e83e8f1))
* **instructions:** keep explicit file bindings through target unlink and pre-existing links ([519f49d](https://github.com/sebastian-software/dalo/commit/519f49d5f70ec402b3eef660c188db25c12f2153)), closes [#1172](https://github.com/sebastian-software/dalo/issues/1172) [#1173](https://github.com/sebastian-software/dalo/issues/1173)
* **instructions:** keep read-only stale files and carried renders consistent ([fb1bb7c](https://github.com/sebastian-software/dalo/commit/fb1bb7ca24a5b58ccb1a974aa425b2e6b750eab1))
* **instructions:** keep shared bindings apart when naming a linked target file ([9aafc7d](https://github.com/sebastian-software/dalo/commit/9aafc7dd57fc2bfa7542647cce4b20374dd9be70))
* **instructions:** keep shared-file disables from losing edits or entries ([2340470](https://github.com/sebastian-software/dalo/commit/2340470863149020f8724ac4e37c5eb262e0fcf7))
* **instructions:** limit deleted case-alias recognition to disable cleanup ([fad3ac7](https://github.com/sebastian-software/dalo/commit/fad3ac7de1af496e75666758c173ce35010b1164))
* **instructions:** recheck adopted bindings after the write lock ([ea9c5af](https://github.com/sebastian-software/dalo/commit/ea9c5afd01d59cb6cf81bdd68ee5167fb5dfdca5))
* **instructions:** record linked target files by their target, not their spelling ([0e681f1](https://github.com/sebastian-software/dalo/commit/0e681f103791a3675b33ea054a64194b454db2e4))
* **instructions:** report a deleted case alias once and probe ancestors ([42346c6](https://github.com/sebastian-software/dalo/commit/42346c635e15e6beb0a24028e009c07f0771349b))
* **instructions:** retire global disables per lock entry, not per file ([157916a](https://github.com/sebastian-software/dalo/commit/157916a6e7f19272503008801879f0aa198e2359)), closes [#1166](https://github.com/sebastian-software/dalo/issues/1166)
* **status:** end options before the reference in the audit blocks hint ([5ba5b2b](https://github.com/sebastian-software/dalo/commit/5ba5b2ba4cbef402fd559f037a7950b6990b0a2f))
* **target:** probe an ancestor's own name when it cannot be listed ([ecf261a](https://github.com/sebastian-software/dalo/commit/ecf261ac03f0c7b625419321c8cc6f0e1e21b7d8))
* **target:** recognize a deleted case-only alias of a native instruction file ([322cac3](https://github.com/sebastian-software/dalo/commit/322cac3deddd1d63d522b884b9c1c50b4d580d74)), closes [#1171](https://github.com/sebastian-software/dalo/issues/1171)

## [2.2.0](https://github.com/sebastian-software/dalo/compare/dalo-v2.1.0...dalo-v2.2.0) (2026-12-18)


### Features

* **mcp:** surface held team updates and accept team source IDs ([39548bb](https://github.com/sebastian-software/dalo/commit/39548bbd1df0578f88d1246301c10356ba3b7320)), closes [#1133](https://github.com/sebastian-software/dalo/issues/1133) [#1134](https://github.com/sebastian-software/dalo/issues/1134)
* **sync:** report which skills each advanced source changed ([99fdf35](https://github.com/sebastian-software/dalo/commit/99fdf35c31b8a16948936cd9e4e4c463e097a293)), closes [#1132](https://github.com/sebastian-software/dalo/issues/1132)


### Bug Fixes

* **approval:** keep the qualified-ID suggestion inside a scoped source ([077853c](https://github.com/sebastian-software/dalo/commit/077853cc57106dfaf40747ba392c33c582080461))
* **assistant:** prepare the bundle while sync rebuilds a missing lock.toml ([89f5a6c](https://github.com/sebastian-software/dalo/commit/89f5a6c095c54d1dcd87cfa8df5d77723b3a898f)), closes [#1138](https://github.com/sebastian-software/dalo/issues/1138)
* **assistant:** skip the not-initialized notice while sync rebuilds lock.toml ([21a3bcc](https://github.com/sebastian-software/dalo/commit/21a3bcc1ab7089e52d133bff32693d31d64a1ae4)), closes [#1138](https://github.com/sebastian-software/dalo/issues/1138)
* **audit:** audit delivered prebuilt artifacts before advancing sources ([4d4e3b2](https://github.com/sebastian-software/dalo/commit/4d4e3b2837c40948a774095d3b12bcb50d66ae50)), closes [#1126](https://github.com/sebastian-software/dalo/issues/1126)
* **audit:** bind retained links to their own provider decision ([842a7bb](https://github.com/sebastian-software/dalo/commit/842a7bb4835e1a5d967f2a51cd1224edee1d2534))
* **audit:** check every link decision and team catalog advances ([3cc8845](https://github.com/sebastian-software/dalo/commit/3cc88456f6d3229edbd09daeecef1fa952f92506))
* **audit:** check retained links through their real destination and decision ([5ab8ace](https://github.com/sebastian-software/dalo/commit/5ab8ace9982d3691fcef0afc630b797242d72e2e))
* **audit:** cover provider decisions, linked paths, and fresh staging in staged audits ([3cb8b99](https://github.com/sebastian-software/dalo/commit/3cb8b992096ac7ffdc320ff91d5a00729eba354d))
* **audit:** scan each source's staged candidates once for pending hints ([79e4f01](https://github.com/sebastian-software/dalo/commit/79e4f01ae0da5b0090231085112c28c69122abad))
* **cli:** escape select and sync output, keep real conflicts without Git ([2efb739](https://github.com/sebastian-software/dalo/commit/2efb739c5c081e5a0bbbab57a7f6a20d7f800c70))
* **cli:** keep the Git said paragraph break in human errors ([9ebff53](https://github.com/sebastian-software/dalo/commit/9ebff53d83017f79ff3cda34932b4c37422deab9)), closes [#1131](https://github.com/sebastian-software/dalo/issues/1131)
* **cli:** list man page subcommands without dalo-*(1) references ([eb9c594](https://github.com/sebastian-software/dalo/commit/eb9c5941c516e637badf1d92446d98bdf739bac1)), closes [#1148](https://github.com/sebastian-software/dalo/issues/1148)
* **cli:** reject the `<reason>` placeholder as a risk-acceptance reason ([03caaa7](https://github.com/sebastian-software/dalo/commit/03caaa72f002a9613c898c3c141ca19265374213))
* **cli:** split the Git said paragraph only at its recorded offset ([c2568d3](https://github.com/sebastian-software/dalo/commit/c2568d3f3c02e71cc69a03c8950bcc8c11c2129f))
* **cli:** suggest qualified IDs and name concrete next steps in copy ([ff4e13e](https://github.com/sebastian-software/dalo/commit/ff4e13ebb5f8de263eecdd344e8bcc61874b19df)), closes [#1155](https://github.com/sebastian-software/dalo/issues/1155)
* **git:** report a missing Git executable instead of os error 2 ([9db09d0](https://github.com/sebastian-software/dalo/commit/9db09d02e275331422ef6163398df8effe77b378)), closes [#1130](https://github.com/sebastian-software/dalo/issues/1130)
* **hook:** probe provider versions serially as before ([4203572](https://github.com/sebastian-software/dalo/commit/420357288fb55a765956a075297232359661b783))
* **hook:** retry failed provider probes and keep hooks a probe never reached ([2d52463](https://github.com/sebastian-software/dalo/commit/2d5246333686f4244f8cb10f7537cdddbe40b239))
* **hook:** stream-hash staged tool closures during dispatch ([a7477c8](https://github.com/sebastian-software/dalo/commit/a7477c8475e17837499ae3be4af4d54b099c3dc5)), closes [#1144](https://github.com/sebastian-software/dalo/issues/1144)
* **installer:** explain a missing release archive or checksum ([0966f46](https://github.com/sebastian-software/dalo/commit/0966f463a3cd6ad9f63ae85a447b2440e075d7fe)), closes [#1153](https://github.com/sebastian-software/dalo/issues/1153)
* **instructions:** accept an untracked block equal to the current render ([9d7ee7c](https://github.com/sebastian-software/dalo/commit/9d7ee7c2b8de73e4d03bbb53d3b2c88326b26ce6))
* **instructions:** clear lock entries of every path a disabled file merged ([01a1c7c](https://github.com/sebastian-software/dalo/commit/01a1c7c317d7fdcb5b441ac2faf533cb048b8e23))
* **instructions:** disable orphaned blocks when a pack is disabled everywhere ([85a141f](https://github.com/sebastian-software/dalo/commit/85a141f6d4f48cb9e93e7ffe799def47d17fd998))
* **instructions:** keep blocks of removed targets instead of removing them ([0d4b029](https://github.com/sebastian-software/dalo/commit/0d4b0293e90b60be4f1a0bcd89a8714b483b8477))
* **instructions:** keep unlink atomic and trust known renders over fence guesses ([62ee125](https://github.com/sebastian-software/dalo/commit/62ee125286799e4965d1dffaa0672bd07d24ee79))
* **instructions:** lock and edit a file two targets share only once ([9f6768a](https://github.com/sebastian-software/dalo/commit/9f6768a76d752e607762608eafc7bf63912acd8d))
* **instructions:** make edited-block recovery advice work when followed ([63e6ee2](https://github.com/sebastian-software/dalo/commit/63e6ee2fd40c0c90ad62f2ba645bcaa15dda73f4))
* **instructions:** name a drifted block as the sync blocker with safe fixes ([5263109](https://github.com/sebastian-software/dalo/commit/526310951029edd8986b40c6e6da79d969bda2b2)), closes [#1128](https://github.com/sebastian-software/dalo/issues/1128)
* **instructions:** offer no command for an orphaned block in a shared file ([0b5122b](https://github.com/sebastian-software/dalo/commit/0b5122bde4c4ec6c48474783485d75dbe1bf8aa5))
* **instructions:** refuse per-file disable of a global pack on a linked file ([3d8ba01](https://github.com/sebastian-software/dalo/commit/3d8ba019b42a9ea208655ff830653a358aee6280)), closes [#1139](https://github.com/sebastian-software/dalo/issues/1139)
* **instructions:** remove a removed target's block only when Dalo provably owns it ([c02d690](https://github.com/sebastian-software/dalo/commit/c02d69072780d5f1ca7ed43944d6c2de5359ee83))
* **instructions:** remove global blocks of targets dropped from config.toml ([1b86b39](https://github.com/sebastian-software/dalo/commit/1b86b39a5aab1c615f2d33e45fa2766c1406578a)), closes [#1127](https://github.com/sebastian-software/dalo/issues/1127)
* **instructions:** remove only blocks that match their recorded render hash ([a143a2f](https://github.com/sebastian-software/dalo/commit/a143a2fe4b7ae293bfecf5de2fa72b9f28c0ae6d))
* **instructions:** resolve relative lock entries against the store in global disable ([3256ea9](https://github.com/sebastian-software/dalo/commit/3256ea9f790c34295c6f18e4bcf3f504249b975b))
* **instructions:** treat damaged marker spellings and fenced end markers as malformed ([f34d224](https://github.com/sebastian-software/dalo/commit/f34d224224a60d2b9ac9b9152c8ff0683c443908))
* **mcp:** advertise a team source alias only where it resolves ([ae98626](https://github.com/sebastian-software/dalo/commit/ae986264d80411dff46888fee102ad6562223d80))
* **mcp:** build every suggested command with one recovery builder ([e0b4487](https://github.com/sebastian-software/dalo/commit/e0b44873141bf233d20bf1030dc9b4e97fd858b1))
* **mcp:** guard team aliases, core next, and suggested store flags ([70e759d](https://github.com/sebastian-software/dalo/commit/70e759d6a31dd59c17914baa6050dda6ea860fdb))
* **mcp:** keep a placeholder for each helper argument in rebind hints ([9fc3c0a](https://github.com/sebastian-software/dalo/commit/9fc3c0afd828bb7ef6a87d3151ee0966d029fc1d))
* **mcp:** keep doctor bind hints on the broken binding's targets ([2d984bd](https://github.com/sebastian-software/dalo/commit/2d984bd0f511233090c5720c6d269145f21850c5))
* **mcp:** keep recovery hints on their target and printable ([45c0c0c](https://github.com/sebastian-software/dalo/commit/45c0c0ca20659fbcd8d65e2a0cba3bf4628cc417))
* **mcp:** keep suggested commands printable and runnable ([3adbfa4](https://github.com/sebastian-software/dalo/commit/3adbfa40ce1c89fba345ff506c296a5b258ef086))
* **mcp:** name --provider instead of the hidden --harness alias ([a1bb420](https://github.com/sebastian-software/dalo/commit/a1bb420a0b61fd35122e3efb6c3ceb0e2c67cdfe)), closes [#1146](https://github.com/sebastian-software/dalo/issues/1146)
* **mcp:** never suggest a team source ID another source shadows ([9921538](https://github.com/sebastian-software/dalo/commit/99215383590dd6f16ee3c7d4bbe264b376ea0b94))
* **mcp:** resolve DALO_STORE like the CLI before dropping --global ([07b8774](https://github.com/sebastian-software/dalo/commit/07b87747d6a4aa2f434245bee65f58b69d5dbdf5))
* **mcp:** scope relocation hints to the affected provider ([6d75b50](https://github.com/sebastian-software/dalo/commit/6d75b50d5f8e0b3bba5af665c78138e177c721fc))
* **mcp:** scope take-over, unbind and login hints to their target and store ([484cd06](https://github.com/sebastian-software/dalo/commit/484cd06e705ec3c8c5e8e7a93439ffc821e12fd5))
* **mcp:** suggest --from-harness only while the held entry holds the stored helper ([be49488](https://github.com/sebastian-software/dalo/commit/be49488b4e1d1c7c4c7c6fa5a7c5f5b0b430ec5d))
* **mcp:** suggest a runnable bind after a binding origin change ([ae6f6d8](https://github.com/sebastian-software/dalo/commit/ae6f6d859da3284cf7d69d1d68b7edffcbd41163))
* **mcp:** suggest next --all-targets when held selections span targets ([77ae545](https://github.com/sebastian-software/dalo/commit/77ae545e1bd9762449501324ac04466ce32675e9))
* **npm:** load undici lazily and detect libc without the runtime report ([1a14636](https://github.com/sebastian-software/dalo/commit/1a14636fab2f1094f40a6447923b5191780161a0)), closes [#1135](https://github.com/sebastian-software/dalo/issues/1135)
* **site:** generate the sitemap from PAGES and fix docs sharing and reflow ([f073822](https://github.com/sebastian-software/dalo/commit/f073822e4df5f359ec6f5bfeb979c8b4a80b66dd)), closes [#1141](https://github.com/sebastian-software/dalo/issues/1141) [#1151](https://github.com/sebastian-software/dalo/issues/1151) [#1152](https://github.com/sebastian-software/dalo/issues/1152)
* **source:** base the select approval hint on what approve audits ([ab66866](https://github.com/sebastian-software/dalo/commit/ab668664b9b9f8e8660160719e661c2407b7ee7a))
* **source:** keep the Git-missing cause on prefetched checkout HEADs ([81d6d17](https://github.com/sebastian-software/dalo/commit/81d6d1782cba2184ac559f185fff26f6e3dccee9))
* **source:** name only the approvals a selection needs, safely ([17a3c1b](https://github.com/sebastian-software/dalo/commit/17a3c1bac28c6c7c0628d2d64d8b3a95f0900ec0))
* **source:** name the approval step after selecting an unapproved catalog skill ([b89ec2b](https://github.com/sebastian-software/dalo/commit/b89ec2b9f0b717bba2991f1bb062f070768d20fa)), closes [#1154](https://github.com/sebastian-software/dalo/issues/1154)
* **status:** base pending-approval hints on what approve audits ([8d2b2a9](https://github.com/sebastian-software/dalo/commit/8d2b2a94c4d2d65328daebbbc9a05888c45b693b))
* **status:** end options before the reference in pending-approval hints ([ac0e4ba](https://github.com/sebastian-software/dalo/commit/ac0e4babb5de81dc9880eebba36dbae55ffa909a))
* **status:** keep concurrent Git reads fail-closed under low descriptor limits ([55111fd](https://github.com/sebastian-software/dalo/commit/55111fd22ed45ede7314644903d3c0089f0f4674))
* **status:** keep dirty checks serial ([b53a168](https://github.com/sebastian-software/dalo/commit/b53a168625c05bb3629662ebd7c3051ffe0d04fb))
* **status:** keep pasted hints safe and review blocked pending skills first ([9591619](https://github.com/sebastian-software/dalo/commit/9591619ff5986b2f8bf9dda0099439737b2bdd80))
* **status:** retry every failed concurrent Git read serially ([06f906b](https://github.com/sebastian-software/dalo/commit/06f906bae3e9e83f2cdf2f378228b39771eb08b0))
* **status:** run read-path Git reads and provider probes concurrently ([b321254](https://github.com/sebastian-software/dalo/commit/b3212548dd911ef558cad7a2f72d472781355880)), closes [#1136](https://github.com/sebastian-software/dalo/issues/1136)
* **status:** say a failed dirty check degrades sync instead of blocking it ([7eb307e](https://github.com/sebastian-software/dalo/commit/7eb307ecda8e5e349921f070ea16818079d2342c))
* **store:** read store files without blocking on a FIFO ([fa17351](https://github.com/sebastian-software/dalo/commit/fa17351f2c762ac7a647a584c47b081dac1d9d1b))
* **store:** rebuild a missing lock only against valid approvals and no lock entry ([bd0fb1b](https://github.com/sebastian-software/dalo/commit/bd0fb1b0658092ee60558c694f23ed2840575184))
* **store:** refuse symlinked and special store files instead of writing through them ([d8e688d](https://github.com/sebastian-software/dalo/commit/d8e688d73c0feea1610f814d51de01cf55df72e2))
* **store:** write symlinked store files through to a verified target ([6c69662](https://github.com/sebastian-software/dalo/commit/6c696628f57f188fa8f27e9fd1ab128a90e15309)), closes [#1149](https://github.com/sebastian-software/dalo/issues/1149)
* **store:** write through symlinked store files instead of replacing them ([0de0c86](https://github.com/sebastian-software/dalo/commit/0de0c862498c7a616b76e479b9fd13c1628083ef)), closes [#1149](https://github.com/sebastian-software/dalo/issues/1149)
* **sync:** find changed skills of scoped sources behind symlinks ([515ea89](https://github.com/sebastian-software/dalo/commit/515ea89f58e162837a6d1cdca8e26df7dd715357))
* **sync:** keep a degraded catalog slot blocked when its link is gone ([0b35ad1](https://github.com/sebastian-software/dalo/commit/0b35ad1638d79ed82bdf8e07fc9f63c6e8e36eef))
* **sync:** keep sync's exit code without Git and say why once ([c51e479](https://github.com/sebastian-software/dalo/commit/c51e4798719b4e2ec36cc5e5d34416a197355362))
* **sync:** report unknown changes when a scoped root's symlink moves ([0d335e8](https://github.com/sebastian-software/dalo/commit/0d335e832810e98146cd8b006a26a197a68e6381))
* **sync:** report unknown skill changes behind a symlinked scoped root ([84b9e85](https://github.com/sebastian-software/dalo/commit/84b9e853cd63a71a067e4575c5905735fde50d2a))
* **sync:** resolve each source HEAD once when a plugin is selected ([bf91a7e](https://github.com/sebastian-software/dalo/commit/bf91a7efff9d044deb1e53d66c80700c775950f9)), closes [#1143](https://github.com/sebastian-software/dalo/issues/1143)
* **team:** keep catalog checkouts Dalo cannot prove and preserve 2.1 selector results ([58c07b2](https://github.com/sebastian-software/dalo/commit/58c07b2ab6f9946145a2a14b580131368c8c34c8))
* **team:** keep skipped team catalogs safe, approved, and visible ([3808259](https://github.com/sebastian-software/dalo/commit/3808259c6435ac20ecba8bfbf43cb482f38acd68))
* **team:** keep the 2.1 record for a shared name that loses its slot ([71eba68](https://github.com/sebastian-software/dalo/commit/71eba68f02079c979f1ced9c89b5e05b78741b3c))
* **team:** keep the 2.1 selector reference whenever it delivers the choice ([fafa45a](https://github.com/sebastian-software/dalo/commit/fafa45add09dc17a2b963df498d9cdceb5179c91))
* **team:** keep user refs and other catalogs' checkouts, hold rollback handles ([b2c077d](https://github.com/sebastian-software/dalo/commit/b2c077d8208e08146c84869de875f95a380dbf02))
* **team:** prove catalog checkout ownership and keep 2.x selector results ([841cfa8](https://github.com/sebastian-software/dalo/commit/841cfa8dc47232afc7136cb0d247e2ec7e5dbbbc))
* **team:** refuse to overwrite a manifest saved during selector checks ([1b074fc](https://github.com/sebastian-software/dalo/commit/1b074fce99389a9f1a0fa6e220f5cafb25a5ad05))
* **team:** verify catalog selectors and degrade only the broken catalog ([0a30b08](https://github.com/sebastian-software/dalo/commit/0a30b08b7129af4e76b64c856a348068adbea917)), closes [#1129](https://github.com/sebastian-software/dalo/issues/1129)
* trust recorded renders on enable and keep target link atomic ([657e24a](https://github.com/sebastian-software/dalo/commit/657e24aca35e34e3ef171e094975c79f97db5227))

## [2.1.0](https://github.com/sebastian-software/dalo/compare/dalo-v2.0.0...dalo-v2.1.0) (2026-12-17)


### Features

* **assistant:** review team catalog dependencies and explain changes ([48792bf](https://github.com/sebastian-software/dalo/commit/48792bf69fe70203ad0e60ea8f03041b1d474eb9))


### Bug Fixes

* **team:** honor catalog paths when reviewing pin updates ([0e7c71b](https://github.com/sebastian-software/dalo/commit/0e7c71bd2b7b72ae996ce64146a00807b7ec1ef5))

## [2.0.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.13.0...dalo-v2.0.0) (2026-12-16)


### ⚠ BREAKING CHANGES

* **cli:** Unify 2.0 CLI flags without legacy aliases:
    - promote --target <team> -> promote --to <source>
    - source add --subpath <dir> -> source add --path <dir>
    - team catalog add --version <rev> -> team catalog add --ref <rev>
    Document --namespace on team catalog add and record all removed 1.x flags
    in docs/upgrading.md.
* config.toml moves to schema version 3 (targets and global instructions are persisted declaratively), dalo instructions enable/disable default to all linked native targets when no file or --target is given, and dalo target unlink removes Dalo-owned managed global instruction blocks. Existing 1.x stores remain readable and can migrate with dalo migrate-v2.

### Features

* **antigravity:** add full Google Antigravity parity across agents, plugins, hooks, and MCP ([bc357d7](https://github.com/sebastian-software/dalo/commit/bc357d740c6589a28090dde3650ee75334f906af))
* **cli:** consolidate agent-stack CLI, graduate mcp, and activate instruction packs in plugin review ([81766fc](https://github.com/sebastian-software/dalo/commit/81766fc4b1a00c3483bfa8e8575fa38d13d0ce08))
* **cli:** unify 2.0 flags and fix instruction refresh, help, and manpage ([53b11f1](https://github.com/sebastian-software/dalo/commit/53b11f196184fe18d180f5943f0961deb58711bb))
* **mcp:** align provider flags and add a compact status summary ([0f3316b](https://github.com/sebastian-software/dalo/commit/0f3316bf66cf06a93e3f82adb601f33d3ec9f3e3))
* **mcp:** bind machine-local header helpers to team MCP servers ([b6bc458](https://github.com/sebastian-software/dalo/commit/b6bc4589e16063a79d7b9590a1a1997c2dc9266d)), closes [#1117](https://github.com/sebastian-software/dalo/issues/1117)
* **mcp:** complete OAuth logins from an agent conversation ([0ea07ad](https://github.com/sebastian-software/dalo/commit/0ea07adc351f9c06885d520a86fefef54c531a8f))
* streamline v2 CLI UX, instructions, plugins, and core MCP status ([e0070d3](https://github.com/sebastian-software/dalo/commit/e0070d3efa1336f803b7de9b1a879d997fcf9688))
* unify declarative store v3, target-driven global instructions, and guided 1.x migration ([ae54a14](https://github.com/sebastian-software/dalo/commit/ae54a143ed19e16e26bf9a11076046d39243425a))


### Bug Fixes

* **ci:** run Corepack inside the site package and lock its pnpm version ([7501e81](https://github.com/sebastian-software/dalo/commit/7501e812aa3aa675e4fcb10509f1eed2a42764c8))
* enforce read-only inspection, transactional plugin review, and project-scope guidance ([ecab7ce](https://github.com/sebastian-software/dalo/commit/ecab7ced351b5b12d32b820e417facb616ea578b))
* harden performance, error context, failpoints, and packaging hygiene ([fe3ed7c](https://github.com/sebastian-software/dalo/commit/fe3ed7c02d020b76ee4f75fe10a5629c8dcd8b51))
* **hooks:** harden dispatch, sidecar splicing, baselines, and doctor checks ([601c5df](https://github.com/sebastian-software/dalo/commit/601c5df637d30135f54467cee9a1806c8ed4236f))
* **hooks:** translate Antigravity hook dispatch output and input contract ([9c58ca9](https://github.com/sebastian-software/dalo/commit/9c58ca97c4feacb5129dc61b81a02f1d0a3340ba)), closes [#1061](https://github.com/sebastian-software/dalo/issues/1061)
* **mcp:** harden approval views, uninstall UX, status/doctor alignment, and docs ([685f3d8](https://github.com/sebastian-software/dalo/commit/685f3d88c6486cb7d1e88ba25b55918748ced6ca))
* polish clippy lints, rustdoc links, and audit-aligned integration assertions ([7113510](https://github.com/sebastian-software/dalo/commit/71135102d5b1be979e5c667088fe0e4c2c146897))
* protect instruction edits and separate recovery from store migration ([8972f95](https://github.com/sebastian-software/dalo/commit/8972f95f1e36b619f35d8cada09dc31894e4f758))
* **status:** distinguish promoted packs from missing target deliveries in v2 migration hint ([d3aa4a8](https://github.com/sebastian-software/dalo/commit/d3aa4a8050615b660235e9c3f1183f1260a9aa76)), closes [#1059](https://github.com/sebastian-software/dalo/issues/1059)
* **store:** guard checkouts, path containment, state compatibility, and locks ([19f0841](https://github.com/sebastian-software/dalo/commit/19f084124db73dc7b69cd83bc7d407ccd437d0e5))
* **v2:** prevent sync deadlock, preserve edited migration blocks, and harden declarative store ([815c808](https://github.com/sebastian-software/dalo/commit/815c8085dfc5b01fc62f3b556be3bb0dea63eea4))

## [1.13.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.12.0...dalo-v1.13.0) (2026-12-09)


### Features

* adopt app-tracking 0.11 telemetry and update statistics ([e8b7092](https://github.com/sebastian-software/dalo/commit/e8b709211a50e181d1a127b75b393ecc11ca19da))
* **target:** add built-in Google Antigravity target ([e2883e4](https://github.com/sebastian-software/dalo/commit/e2883e4f47b48b6e96fda90b4acd3b60caf15d88))

## [1.12.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.11.1...dalo-v1.12.0) (2026-12-07)


### Features

* add MCP management as a beta command ([58a4b25](https://github.com/sebastian-software/dalo/commit/58a4b256ad3f110ebec5dc418a0c5a0c0ab9c4f2))
* link named instances of agent providers ([62a6008](https://github.com/sebastian-software/dalo/commit/62a600875b5fd75e0bf31b5534b08e113db06527))


### Bug Fixes

* **deps:** update rustix to resolve advisory ([99a15ee](https://github.com/sebastian-software/dalo/commit/99a15eee0551f5c4528ae78e8c067f2711781765))
* **git:** warn on every use of unencrypted git:// sources ([72868d8](https://github.com/sebastian-software/dalo/commit/72868d8472ad4eafdcad15cb2720ca7c523b952d))
* harden generators, hooks, and catalog handling ([e4fdd2a](https://github.com/sebastian-software/dalo/commit/e4fdd2ab3cfac710677461c6185cb382a15410cb))
* honor Cargo target directory without a new dependency ([b5bb887](https://github.com/sebastian-software/dalo/commit/b5bb887eca4368022c697b441b339e0e3b8ef120)), closes [#1050](https://github.com/sebastian-software/dalo/issues/1050)
* **npm:** forward cancellation to native binary ([6f09f20](https://github.com/sebastian-software/dalo/commit/6f09f20016e2d7bef29c5e57b2c0f6fb40bd6e52))
* **npm:** update undici and align Node support ([2ac5e64](https://github.com/sebastian-software/dalo/commit/2ac5e64ced024520171e725296eb3f92ef119878))
* preserve wide YAML integers and update serde_json ([8bab7a5](https://github.com/sebastian-software/dalo/commit/8bab7a537e3fb43fc0a9475cb3c58d534c4fd0a3))
* remove redundant clones flagged by Clippy ([bc7e19b](https://github.com/sebastian-software/dalo/commit/bc7e19bb4e11eed0da3a277970229f671efd3519))
* use Cargo-reported executables in validation scripts ([c41d254](https://github.com/sebastian-software/dalo/commit/c41d25433f4932ba2692fbc62893c7514b774fc1)), closes [#1050](https://github.com/sebastian-software/dalo/issues/1050)

## [1.11.1](https://github.com/sebastian-software/dalo/compare/dalo-v1.11.0...dalo-v1.11.1) (2026-11-10)


### Bug Fixes

* **audit:** accept exact pending team catalog candidates ([e36bc32](https://github.com/sebastian-software/dalo/commit/e36bc32815ec8c807af3ea6d2b7b717d8d47e7e8)), closes [#1032](https://github.com/sebastian-software/dalo/issues/1032)
* **deps:** update the passive version SDK ([6c705fd](https://github.com/sebastian-software/dalo/commit/6c705fd0981fe0f99f65e48f354b56f027de23d3))

## [1.11.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.10.0...dalo-v1.11.0) (2026-10-23)


### Features

* **cli:** group top-level help, unify the tagline, and add --color ([da1932f](https://github.com/sebastian-software/dalo/commit/da1932f5fb75cfbe04b1e9485cd29d675c387203))
* **cli:** quieter human output ([369a30d](https://github.com/sebastian-software/dalo/commit/369a30d19d94a76518d6e2a60e8145de6fd0db6f))
* **site:** follow the OS color scheme with a dark palette ([bef0030](https://github.com/sebastian-software/dalo/commit/bef0030c78d43823aa3f27c0af5c4dcac23f1047))
* **site:** one message and a lighter landing page ([e7c849c](https://github.com/sebastian-software/dalo/commit/e7c849c27aa895734b7528ee4fbd24ad2672eb42))


### Bug Fixes

* **cli:** offer the same slot fixes in status and sync ([7570a6a](https://github.com/sebastian-software/dalo/commit/7570a6a4f7f0e33c01d18bb97cce2de7cd07f160))
* share GitHub release feed across installations ([adf65e9](https://github.com/sebastian-software/dalo/commit/adf65e9df9d27b29fd0dc8cf75f0ca7b1d2f5ebf))
* **site:** swap the dark logo through picture, not CSS content ([c2c2475](https://github.com/sebastian-software/dalo/commit/c2c24751d0baff24c33d7fe72da2483809f66661))
* **status:** list a pending skill once, as waiting for approval ([00de9da](https://github.com/sebastian-software/dalo/commit/00de9da064def0a1a94acfaf95220329d2921386))
* use shared distribution-aware update checks ([763d659](https://github.com/sebastian-software/dalo/commit/763d659132278dc7cc5b2a8c4d3bba4a2bf2f767))

## [1.10.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.9.0...dalo-v1.10.0) (2026-10-22)


### Features

* bootstrap the packaged assistant on first use ([d2416d0](https://github.com/sebastian-software/dalo/commit/d2416d0529948e2215926c868204af4a5d5061cd))
* install the bundled assistant during normal setup ([cd1b83e](https://github.com/sebastian-software/dalo/commit/cd1b83e462fec660d52fcc01267e8a452c773050))
* **team:** track opted-in catalog branches on sync ([9b52e36](https://github.com/sebastian-software/dalo/commit/9b52e36c54de598f1f2c01d4e5bd991272ec9151))


### Bug Fixes

* **catalog:** preserve explicit paths for duplicate slots ([f2e3f81](https://github.com/sebastian-software/dalo/commit/f2e3f81b1d609ee4700864f2c2a6b6f1f5cd94fa))
* **catalog:** reject ambiguous slots and clean replacements ([3ee8173](https://github.com/sebastian-software/dalo/commit/3ee817372fae02b7a0be64a6aa39d6709c90b856))
* **deps:** patch TLS trust validation advisories ([808f528](https://github.com/sebastian-software/dalo/commit/808f528b1c713f6cc8a07413a538c8dab628802c))
* **deps:** update ci tooling ([5c6dc74](https://github.com/sebastian-software/dalo/commit/5c6dc74d1b6e63c4e7c24fcddc14a9dbf5f6dbfc))
* **git:** configure promisor remote before filtered fetch ([50f2c42](https://github.com/sebastian-software/dalo/commit/50f2c42ecaa4fe9f6d846a8576ef404bd517aafb))
* resolve repository audit findings ([702f0cd](https://github.com/sebastian-software/dalo/commit/702f0cd5af78650631a5b0e61f68e17aba48e545))

## [1.9.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.8.1...dalo-v1.9.0) (2026-10-15)


### Features

* **team:** acquire scoped catalog paths with sparse checkouts ([308829f](https://github.com/sebastian-software/dalo/commit/308829f0c491dbc22a9be97da0e69f822b53cd62))


### Bug Fixes

* **deps:** update react monorepo to v19.3.1 ([bd8a34d](https://github.com/sebastian-software/dalo/commit/bd8a34d3a52294960c380372b465b7befafc7084))

## [1.8.1](https://github.com/sebastian-software/dalo/compare/dalo-v1.8.0...dalo-v1.8.1) (2026-10-15)


### Bug Fixes

* **deps:** update ci tooling ([907f2e5](https://github.com/sebastian-software/dalo/commit/907f2e5797ce6a46b40c3b7ae5046f00296fc584))
* **deps:** update dependency marked to v18.1.1 ([30dd729](https://github.com/sebastian-software/dalo/commit/30dd72920324cc98ccd0ed5b3b9b84aa9837a54a))
* **deps:** update dependency undici to v8 ([37e7c48](https://github.com/sebastian-software/dalo/commit/37e7c48ed41d9061abe0d859e4335ce1690c8e1c))
* **deps:** update jdx/mise-action action to v5 ([f1af278](https://github.com/sebastian-software/dalo/commit/f1af278cf2dedadd65b17de2206b16b2dd6fc97f))
* **deps:** update remotion to v4.0.535 ([6c17340](https://github.com/sebastian-software/dalo/commit/6c17340234486dcdbb2ff5f3f4838f4b4e609b9b))
* **project:** resolve skills relative to source path ([1b1a22b](https://github.com/sebastian-software/dalo/commit/1b1a22bf46ed1a1fc74b5e879b9900bbfbcd87f1))

## [1.8.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.7.0...dalo-v1.8.0) (2026-10-14)


### Features

* **project:** scope project source checkouts ([1ed7e35](https://github.com/sebastian-software/dalo/commit/1ed7e355c0740ce50750d7937b43a3700ff3011b))


### Bug Fixes

* **ci:** refresh docs and update rustls ([826e5ef](https://github.com/sebastian-software/dalo/commit/826e5ef50939fbde0d394dc6bfa1fbe7138d0b15))

## [1.7.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.6.0...dalo-v1.7.0) (2026-10-13)


### Features

* **project:** fetch pinned sources without repository history ([0512581](https://github.com/sebastian-software/dalo/commit/051258184a61c0f0e60017fe275c79954e5fd8ee))


### Bug Fixes

* **project:** support shallow acquisition with older Git ([fdf26a6](https://github.com/sebastian-software/dalo/commit/fdf26a67b5a1e72ac6daa12a4606c318ba872353))

## [1.6.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.5.1...dalo-v1.6.0) (2026-10-13)


### Features

* **site:** explain shared team skills with an animation ([15019d2](https://github.com/sebastian-software/dalo/commit/15019d2305d4942798c6107fc0bd0b8b13021aef))
* **site:** illustrate pin updates, approvals, and file ownership ([5f4f161](https://github.com/sebastian-software/dalo/commit/5f4f161e13a94a57d7ceb3c9997796cc94421381))
* **site:** play the promo film from the hero ([94f0b4d](https://github.com/sebastian-software/dalo/commit/94f0b4dcbe0800202f44878471541d01e3e19426))
* **video:** add the promo film with score and voiceover pipeline ([ffdb9f5](https://github.com/sebastian-software/dalo/commit/ffdb9f56ebf5b04681e47d885ecea7d8bd293702))


### Bug Fixes

* **site:** clarify approvals and improve mobile setup guidance ([741c582](https://github.com/sebastian-software/dalo/commit/741c5824e15582c628efa7cdb0d04e521d221850))
* **site:** clarify onboarding and show copy errors ([c4e5d41](https://github.com/sebastian-software/dalo/commit/c4e5d41931423a8579e60124b582490ea1fe331e))
* **site:** clarify product value and keep setup steps together ([20bacf1](https://github.com/sebastian-software/dalo/commit/20bacf15a879f1defb5cb75050cfc44f6cfa6a5e))
* **site:** drop the privacy summary from the footer ([be7b88a](https://github.com/sebastian-software/dalo/commit/be7b88a253ee8c6457dba5d529cc6a94a605587e))

## [1.5.1](https://github.com/sebastian-software/dalo/compare/dalo-v1.5.0...dalo-v1.5.1) (2026-10-09)


### Bug Fixes

* **project:** scope symlink inventory warnings to declared skills ([01f893c](https://github.com/sebastian-software/dalo/commit/01f893c4759680dd3fca4dee61a7822a7454dcd2))

## [1.5.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.4.0...dalo-v1.5.0) (2026-10-09)


### Features

* **audit:** report Agent Skills spec conformance findings ([ae20f97](https://github.com/sebastian-software/dalo/commit/ae20f970b444eeb5ad15b7494e27a1bef766ff9c))
* **binary:** approve, fetch, verify, and expose declared release binaries ([76a6896](https://github.com/sebastian-software/dalo/commit/76a6896e42b07c48e7a0eedc211db7857ea1b7e2))
* **binary:** record staged binaries in the lock and clean them up on revoke and removal ([5d815bd](https://github.com/sebastian-software/dalo/commit/5d815bd80aaf8da0a6f9c67c9e616495d42e6594)), closes [#937](https://github.com/sebastian-software/dalo/issues/937)
* **doctor:** warn when a skill's declared commands are missing from PATH ([d0f611c](https://github.com/sebastian-software/dalo/commit/d0f611c8659035d538ddcdb3fa9d205009e769e5)), closes [#934](https://github.com/sebastian-software/dalo/issues/934)
* let project declarations approve their selection ([3ab4ce6](https://github.com/sebastian-software/dalo/commit/3ab4ce69706a28ce540daaef8660193f13dee2c7)), closes [#939](https://github.com/sebastian-software/dalo/issues/939)
* **skills:** declare verified release binaries in SKILL.md frontmatter ([ca7a356](https://github.com/sebastian-software/dalo/commit/ca7a3565104cdfa3f5b4df8a87b0469a0d78d628))
* **skills:** surface the Agent Skills compatibility field ([5f3f38e](https://github.com/sebastian-software/dalo/commit/5f3f38ef27da5eed00f379f0201cca0a0e31792d))
* **sync:** note declared skill commands missing from PATH ([6687fca](https://github.com/sebastian-software/dalo/commit/6687fca8dd4551efc2e74bb6d78dd1c4b776469d)), closes [#934](https://github.com/sebastian-software/dalo/issues/934)


### Bug Fixes

* **binary:** resolve relative redirect locations against the request URL ([70c0413](https://github.com/sebastian-software/dalo/commit/70c04139b73b2a5436ffffb4fe2c3ff0bfe9a0a6))
* **inventory:** tolerate 128-bit integers in compatibility and metadata ([83eeaba](https://github.com/sebastian-software/dalo/commit/83eeaba2b2b119e7ed1273ca6da027debfeeeccf))
* keep project installs out of global provider hook files ([bbff62e](https://github.com/sebastian-software/dalo/commit/bbff62e1f655f6211db763d5e74124a229c0fa04)), closes [#940](https://github.com/sebastian-software/dalo/issues/940)
* limit declaration approval to the declared closure ([0c5358f](https://github.com/sebastian-software/dalo/commit/0c5358f51214861a476888511dde4c34c5be3bba)), closes [#939](https://github.com/sebastian-software/dalo/issues/939)

## [1.4.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.3.0...dalo-v1.4.0) (2026-10-01)


### Features

* publish Debian release packages ([b14f87c](https://github.com/sebastian-software/dalo/commit/b14f87cc2b7e7595a175585daa25cc90d37d810b))


### Bug Fixes

* **ci:** include the packaged manpage in lifecycle tests ([4315cf0](https://github.com/sebastian-software/dalo/commit/4315cf06325b6dabf71ae937363f7cb6409a94cc))
* **packaging:** recognize architecture-specific ELF loaders ([b19574b](https://github.com/sebastian-software/dalo/commit/b19574b01ac0a287bd827c30e1482f13395754a0))

## [1.3.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.2.1...dalo-v1.3.0) (2026-09-30)


### Features

* **instructions:** adopt edited source blocks as local packs ([b068746](https://github.com/sebastian-software/dalo/commit/b068746274bad4e8afe8a65451653a13372f6e0c))
* **project:** reconcile declared source and skill removals ([fa1d577](https://github.com/sebastian-software/dalo/commit/fa1d577185669066fe8f16a93aa70c4840bb6dd4))
* **team:** open reviewed catalog pin update pull requests ([e564b12](https://github.com/sebastian-software/dalo/commit/e564b127a96da7eb54f728bb7c4e702c32206381))


### Bug Fixes

* **deps:** refresh video renderer dependencies ([14456fa](https://github.com/sebastian-software/dalo/commit/14456fa9ad4e8140e34070ae9d6bd04e1f480007))
* **deps:** update installer undici to 6.29.0 ([19a3864](https://github.com/sebastian-software/dalo/commit/19a38643f0b2e6d0a06f630f4cbbe72a95db6fce))

## [1.2.1](https://github.com/sebastian-software/dalo/compare/dalo-v1.2.0...dalo-v1.2.1) (2026-09-29)


### Bug Fixes

* **project:** recheck all skill approvals on pin updates ([0da1269](https://github.com/sebastian-software/dalo/commit/0da126959d1d1d5d073e5342fab80b82cbee0fd2))

## [1.2.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.1.0...dalo-v1.2.0) (2026-09-29)


### Features

* **project:** add review-first source declarations ([97388bc](https://github.com/sebastian-software/dalo/commit/97388bcf928c73d60e08bbc392a5f321d0bf951a))
* **project:** add review-first source updates ([e58ec1e](https://github.com/sebastian-software/dalo/commit/e58ec1e960436eebdd174004de7590e749f24340))
* **promote:** submit skills through review-first PRs ([a82bd2e](https://github.com/sebastian-software/dalo/commit/a82bd2e94e2eee831dad85e3144ecb60aac1e231))
* **site:** include Cursor in homepage targets ([c7e0ef4](https://github.com/sebastian-software/dalo/commit/c7e0ef4db68b6af81c857052a67671e27e94f8d4))
* **target:** add verified Cursor support ([ddae089](https://github.com/sebastian-software/dalo/commit/ddae089a176263e89da92e9eb1d61c8424e34244))

## [1.1.0](https://github.com/sebastian-software/dalo/compare/dalo-v1.0.0...dalo-v1.1.0) (2026-09-26)


### Features

* **assistant:** suggest skills.sh project migration during inventory ([ef64f01](https://github.com/sebastian-software/dalo/commit/ef64f018359150f6b0dc65f38c1fbe790715bfce))
* discover project scope and add global override ([de85bcd](https://github.com/sebastian-software/dalo/commit/de85bcdb3d656b9e61d43138d104c98aaa266365))
* **migration:** import verified skills.sh project installations ([5c5536d](https://github.com/sebastian-software/dalo/commit/5c5536d89314427bd0627e6e3ad020dc2c41d405))
* restore pinned skills in explicit project scope ([bb6b0a5](https://github.com/sebastian-software/dalo/commit/bb6b0a5707986308ac34625d0467707f0c1e310d))

## [1.0.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.17.0...dalo-v1.0.0) (2026-09-26)


### Features

* add Dalo logo SVG ([eee6b3d](https://github.com/sebastian-software/dalo/commit/eee6b3d4d47d1e4ef7f6284d13bdd02c3ba77b3c))
* **assistant:** add bundled setup and update prompts ([d51e33c](https://github.com/sebastian-software/dalo/commit/d51e33c627e09b84cf14153a631e88c5f9528811))
* **install:** add Nix flake package ([722cf43](https://github.com/sebastian-software/dalo/commit/722cf43ccc57b50130dd356f4aac7131b2be4792))
* **site:** adopt the new logo across the site and README ([1c75fc5](https://github.com/sebastian-software/dalo/commit/1c75fc557442ee17f8a17b0a7e35ef5f2332bde9))
* **site:** bring the docs, spec, and news pages in line with the homepage ([bf75cf7](https://github.com/sebastian-software/dalo/commit/bf75cf749067f1881a662368f4b8b94925f09c9f))
* **site:** redesign the homepage around three core messages ([ae685b6](https://github.com/sebastian-software/dalo/commit/ae685b675412233d9bc28647e8b423c2e5886241))
* **site:** redraw the OG card and demo video, add a drawn wordmark ([70f3849](https://github.com/sebastian-software/dalo/commit/70f3849da0b51315b52616bc61351ee4ba5dd443))
* **site:** set the wordmark in Outfit ExtraBold capitals ([eb21835](https://github.com/sebastian-software/dalo/commit/eb218351a4eabf30935cb87c4658bbe5523213d5))
* **site:** start the homepage stylesheet for the gradient design ([8c4c92f](https://github.com/sebastian-software/dalo/commit/8c4c92f88781e3ef66e647923b1040a99e26a91f))
* **source:** scope Git sources to pinned subpaths ([2e3ff40](https://github.com/sebastian-software/dalo/commit/2e3ff40142fe114550997ed1fa394986d801b010))


### Bug Fixes

* **install:** keep Nix package build separate from integration tests ([a636b96](https://github.com/sebastian-software/dalo/commit/a636b96b004bbdd5763391d45fecc1652ee518c2))
* **site:** close the gaps the homepage critique found ([2e37721](https://github.com/sebastian-software/dalo/commit/2e37721422ededf993194026158ff2e5d2f2f87b))
* **site:** make homepage install and copy paths reliable ([0812ba2](https://github.com/sebastian-software/dalo/commit/0812ba2ef36afa8ba5362a36daf1209631aeb018))
* **update:** let fast commands still deliver the update notice ([603c6b3](https://github.com/sebastian-software/dalo/commit/603c6b365c2b32e157288b0bb3380b8f2138efb5)), closes [#872](https://github.com/sebastian-software/dalo/issues/872)


### Continuous Integration

* **release:** finish 1.0 readiness rehearsal ([8e5ed43](https://github.com/sebastian-software/dalo/commit/8e5ed43a6a6d3c7c922f8c704402ca2ed68cdb30))

## [0.17.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.16.0...dalo-v0.17.0) (2026-09-17)


### ⚠ BREAKING CHANGES

* **release:** the `x86_64-apple-darwin` release target is removed. Intel Macs are no longer supported; Apple Silicon Macs use the `aarch64-apple-darwin` build, and an Intel Mac has to build from source with `cargo install dalo`. 0.16.0 is the last release with a published Intel macOS archive.

### Features

* **release:** drop the x86_64 macOS build ([3323e89](https://github.com/sebastian-software/dalo/commit/3323e89b4c7a49fa428a763f22959411363ddb33))

## [0.16.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.15.1...dalo-v0.16.0) (2026-09-17)


### ⚠ BREAKING CHANGES

* **cli:** the `--refresh` alias is no longer accepted on `audit`, `adopt`, `approve skill`, and `resolve adopt`. Use `--refresh-audit`.
* **cli:** `dalo source select <id> --unselect <skill>...` is no longer accepted. Use `dalo source unselect <id> <skill>...`, which takes the same references and supports the same `--dry-run` and `--json` behavior.
* **cli:** the `--agent` alias for `--reviewer` is no longer accepted on `audit`, `adopt`, `approve skill`, and `resolve adopt`. Use `--reviewer <none|auto|codex|claude|opencode>` instead.
* **cli:** the global `--yes` flag is no longer accepted. It was a documented no-op; remove it from scripts and scheduler invocations. Nothing replaces it, because it never confirmed a prompt, implied `--replace`, created commits, or granted approvals.
* **target:** the `cursor` target ID is removed. `dalo target link cursor <path>` and `dalo target unlink cursor` now fail with an unknown target error. Re-link the same directory with `dalo target link generic ~/.cursor/skills`.

### Features

* **cli:** remove the --refresh alias for --refresh-audit ([ab3d0f6](https://github.com/sebastian-software/dalo/commit/ab3d0f6dafe417ff4911fec6914cb67a79d812cd))
* **cli:** remove the --yes no-op flag ([953cab1](https://github.com/sebastian-software/dalo/commit/953cab11a105507bf4bbbf969cd88a23726d6c8b))
* **cli:** remove the audit --agent reviewer alias ([ed050c8](https://github.com/sebastian-software/dalo/commit/ed050c8e9dcb225e0f047409114cccd8d07df79a))
* **cli:** remove the source select --unselect flag ([bd17999](https://github.com/sebastian-software/dalo/commit/bd179996e8837ad3358ceadb36eafd175813ee52))
* **doctor:** report every pending store migration ([d364a7d](https://github.com/sebastian-software/dalo/commit/d364a7dbf716203ca73089afe0e141b7c07512d6)), closes [#803](https://github.com/sebastian-software/dalo/issues/803)
* **plugins:** specify portable packages and verify real hook contracts ([4edad05](https://github.com/sebastian-software/dalo/commit/4edad05ae207510deef4704f2c46103abb3f4f76))
* **plugins:** validate portable packages and enforce hook contracts ([4fdef50](https://github.com/sebastian-software/dalo/commit/4fdef503716b16fb911767a252daca0e38b67adf))
* **target:** promote OpenCode and drop the unverified Cursor target ([9510d03](https://github.com/sebastian-software/dalo/commit/9510d03cf5e670363e905a5bcdf89af062dbebdd)), closes [#806](https://github.com/sebastian-software/dalo/issues/806)


### Bug Fixes

* **site:** stop the install picker labels and terminal lines from wrapping apart ([8612209](https://github.com/sebastian-software/dalo/commit/861220954c4029e4680c6f4d3a7f1d00a41eee70))
* **site:** wrap the recovery transcripts instead of hiding the next command ([93f5c42](https://github.com/sebastian-software/dalo/commit/93f5c422196d595ea9f987452ae8812a97140897))
* **sync:** name the slot, not the link path, in the conflict repair hint ([e7f3de1](https://github.com/sebastian-software/dalo/commit/e7f3de15965a96e9f112123c9698185f9fbfc778))
* **target:** name every built-in target in the link hint ([929d79b](https://github.com/sebastian-software/dalo/commit/929d79b3c9fcf734b16be3eccb3f086ee474dfc6))
* **test:** make the generator timeout test deterministic under load ([14ed4d5](https://github.com/sebastian-software/dalo/commit/14ed4d5f8c09d566dd8957a82f9e6dc733de2f82)), closes [#859](https://github.com/sebastian-software/dalo/issues/859)
* use the publicly accessible Sebastian footer logo ([9ad7cb4](https://github.com/sebastian-software/dalo/commit/9ad7cb479136d372f2b86ca3a8f6a3083d24d09c))

## [0.15.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.15.0...dalo-v0.15.1) (2026-09-09)


### Bug Fixes

* **approve:** show trust context ([d0591af](https://github.com/sebastian-software/dalo/commit/d0591af4215ecf562697086d8cfc45392a7aa446))
* **autosync:** classify dry-run validation correctly ([1d55886](https://github.com/sebastian-software/dalo/commit/1d55886f703dbc2d5041212602392f85fb2d04d8))
* **catalog:** accept source-qualified skill references ([bab3e24](https://github.com/sebastian-software/dalo/commit/bab3e24d77c854cbd42ddd969ce4187ad0178d48))
* **catalog:** disambiguate qualified skill references ([906feaf](https://github.com/sebastian-software/dalo/commit/906feafa2f0bb160598e226df2b79b22d1b178b5))
* **catalog:** normalize qualified selection input ([cb3e710](https://github.com/sebastian-software/dalo/commit/cb3e710443f703f454a81f02f06b3b941fd40736))
* **catalog:** quote selected removal hint ([531794b](https://github.com/sebastian-software/dalo/commit/531794b38b1b276a6470a3477cf07f6530f70015))
* **catalog:** show legacy unselect recovery command ([7fe3aaa](https://github.com/sebastian-software/dalo/commit/7fe3aaa5ef1b5ff66646aed26cdb884f5d1c5df6))
* **ci:** set up Node before standards marker guard ([ec2ff73](https://github.com/sebastian-software/dalo/commit/ec2ff7322a5cb952aef9ceb655543129f677f9de))
* **cli:** preserve JSON command contracts ([92adf48](https://github.com/sebastian-software/dalo/commit/92adf48ddc4a6d25464990ac03520d140fd8bc5e))
* **cli:** use explicit unselect recovery command ([f9116f4](https://github.com/sebastian-software/dalo/commit/f9116f42d205c67059c7e370ebc93b30e97e7362))
* **deps:** align remotion package versions ([a9fee93](https://github.com/sebastian-software/dalo/commit/a9fee93f9ff3e14146ac2e96ac7a02caa182beff))
* **deps:** update actions/setup-node action to v7 ([6d5f359](https://github.com/sebastian-software/dalo/commit/6d5f3590b435b9a7c4dd8fbd0999f979e2f47876))
* **deps:** update dependency react to v19.2.8 ([3035e04](https://github.com/sebastian-software/dalo/commit/3035e04b3055fcf926affbfefc1aed8779301a81))
* **deps:** update dependency remotion to v4.0.521 ([6ed7ef9](https://github.com/sebastian-software/dalo/commit/6ed7ef93c866688c37264c3bce5a65584703774c))
* **hooks:** preserve adopted empty sidecars ([7ab67e9](https://github.com/sebastian-software/dalo/commit/7ab67e90809aac2d244f5043a28a7e7aebda43b1))
* **instructions:** fall back when exchange rename is unsupported ([15e7bc1](https://github.com/sebastian-software/dalo/commit/15e7bc1fa644a679311babcb181b6fe5f5af2449))
* **inventory:** deduplicate same-source slots ([0d79bb3](https://github.com/sebastian-software/dalo/commit/0d79bb38a1a5b4d4c13aafcc73585ae0da6d462e))
* list approvals without store lock ([d2bed90](https://github.com/sebastian-software/dalo/commit/d2bed90a1d778394b40cde9e94772643db21f81f))
* **lock:** persist post-materialization resolution ([30d93ba](https://github.com/sebastian-software/dalo/commit/30d93baf26e0461f6a770af6390e29dc6107957a))
* **plan:** avoid private rustdoc link ([433683f](https://github.com/sebastian-software/dalo/commit/433683f622c6117c410e1ed2280acb58846187dc))
* **plan:** map namespaced plugin members to target slots ([b693aab](https://github.com/sebastian-software/dalo/commit/b693aab854e87c5337ad437531a6e68cc9cec8c5))
* **plan:** preserve build-from-facts API ([dd057ab](https://github.com/sebastian-software/dalo/commit/dd057aba6b16502fefa6b70462587bfcf48ebfb9))
* **plan:** preserve wrapper skill planning ([1fc5d79](https://github.com/sebastian-software/dalo/commit/1fc5d79eb9e997c0e5a61b3e3bc9f5b065aab166))
* **plan:** simplify API signature test ([90d8ac4](https://github.com/sebastian-software/dalo/commit/90d8ac46c66f9c8746f684f79397515ede5ed6b3))
* reconcile repointed owned symlinks ([715ae27](https://github.com/sebastian-software/dalo/commit/715ae279b1c4d54f44a51f26a8b263dab5016438))
* **sync:** compact pending approval output ([4b14ffa](https://github.com/sebastian-software/dalo/commit/4b14ffa8f4988e145b15cf9374cc64b521b0bde7))

## [0.15.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.10...dalo-v0.15.0) (2026-09-08)


### Features

* **cli:** open --help with the README tagline ([a93f79b](https://github.com/sebastian-software/dalo/commit/a93f79b1154778af86423353f3d4ad175cb009d5))


### Bug Fixes

* **approve:** preserve store context in replay ([e93f130](https://github.com/sebastian-software/dalo/commit/e93f130efea66096910aaf6d0112147425d0724a))
* **approve:** quote path audit commands ([5dd67ba](https://github.com/sebastian-software/dalo/commit/5dd67bac17ac5f84bf4450b7f56a201823391f81))
* **approve:** surface accepted risk context ([c3742ad](https://github.com/sebastian-software/dalo/commit/c3742ad69c4bf1f415feb5fb65e8750412411998))
* **audit:** guide blocked staging review ([179a62a](https://github.com/sebastian-software/dalo/commit/179a62a6f96aae8efdb29b9bec3388ee6d5a8234))
* bound hook dispatcher output joins ([104854b](https://github.com/sebastian-software/dalo/commit/104854b595d326373de50e751061b2d654647b6a))
* **catalog:** reject selection from drifted checkout ([0a83386](https://github.com/sebastian-software/dalo/commit/0a8338639533d0ae05f8c06506262e1ec907efee))
* **catalog:** show unselect command for removed skills ([1203e6c](https://github.com/sebastian-software/dalo/commit/1203e6ce0ad76a295acf9387fc8fa8f33db83557))
* **cli:** clarify revoke sync hint ([9bce664](https://github.com/sebastian-software/dalo/commit/9bce664c75667a80233a39a65527c07ea2a10f9c))
* **cli:** compact remaining human paths ([ebe762a](https://github.com/sebastian-software/dalo/commit/ebe762aab05283ca22b71d5739941b39f7a56492))
* **cli:** preserve review fact compatibility ([41f1e06](https://github.com/sebastian-software/dalo/commit/41f1e066a2a5c2bf5ea39bfc3ee7b42aedaa36ab))
* **cli:** quote hook matcher review output ([7e64dca](https://github.com/sebastian-software/dalo/commit/7e64dcaded8392002a703076ada44a2a964432e7))
* **cli:** quote manifest argv in human output ([af70a1d](https://github.com/sebastian-software/dalo/commit/af70a1d7541943a01c0b3fbc7072e134ed8f0c53))
* **cli:** reject json for plain text generators ([fb4935e](https://github.com/sebastian-software/dalo/commit/fb4935e64fb43c25ff1f5ff0131f8f60df74eb46))
* **cli:** render plugin states for users ([0ee0249](https://github.com/sebastian-software/dalo/commit/0ee02492cc04bc27e0ac235b385f0c2cf8dcdb92))
* **cli:** render review effects in snake case ([7c619f3](https://github.com/sebastian-software/dalo/commit/7c619f3f827e2a38dab1ea2cb057fbb38b66b76f))
* **cli:** report dry-run catalog mutations ([8621860](https://github.com/sebastian-software/dalo/commit/862186001c367885d055bab863dc94457c962f2a))
* **cli:** return team command result directly ([598c2d2](https://github.com/sebastian-software/dalo/commit/598c2d2ae30be0b90d3f3da125a39f6650dce0ee))
* **cli:** signal verification failures ([6723dc9](https://github.com/sebastian-software/dalo/commit/6723dc9afd8e3a187e5a1fe8255d2c2b69338411))
* **delivery:** harden generator sandbox ([fd9a1fd](https://github.com/sebastian-software/dalo/commit/fd9a1fdc9848574733533f0fa7b393a715e4f2fc))
* **delivery:** treat an emptied generator process group as terminated on macOS ([e9c0d26](https://github.com/sebastian-software/dalo/commit/e9c0d2682c21df38f8cc11fb6cb000bbd22ef381))
* **deps:** update react monorepo ([1a1a6a7](https://github.com/sebastian-software/dalo/commit/1a1a6a78d99aa488a6476cdde4fa6b0b7bdf6400))
* **docs:** align source selection references ([30ba817](https://github.com/sebastian-software/dalo/commit/30ba8178eed21dc5d0b718c9c2b5394930d0ad38))
* **docs:** document catalog path selections ([d7facd4](https://github.com/sebastian-software/dalo/commit/d7facd4f9146f19005e3c705a74ea9e5bb91f5d6))
* **docs:** normalize wrapped contract check ([11371e9](https://github.com/sebastian-software/dalo/commit/11371e98e7b8d7a44347eea7485f21e47220e412))
* **docs:** refresh generated reference page ([7195599](https://github.com/sebastian-software/dalo/commit/7195599254293c0080b7600c1d4f7d3db4f29365))
* **docs:** refresh generated site reference ([e4de638](https://github.com/sebastian-software/dalo/commit/e4de6382daad3aee4901d5846191cce59b1343eb))
* **doctor:** clarify catalog recovery guidance ([9ddd970](https://github.com/sebastian-software/dalo/commit/9ddd9704b2dd9a559e33e572fbf00d186dc157b3))
* **error:** preserve instruction pack error API ([6667757](https://github.com/sebastian-software/dalo/commit/66677578e7229d4bb23d1208a1e3b9cb54802a68))
* escape agent and plugin terminal output ([ba652a1](https://github.com/sebastian-software/dalo/commit/ba652a1682ac49b97e55744f74c5aa262b6ba208))
* escape check errors at terminal boundary ([797bcaa](https://github.com/sebastian-software/dalo/commit/797bcaaff902107c81c91463947cabd7a546de80))
* escape selected plugin terminal output ([3fa5b7c](https://github.com/sebastian-software/dalo/commit/3fa5b7c9b1b2bf16f4d0af5f91ad1df139139065))
* escape untrusted terminal report text ([441cc5c](https://github.com/sebastian-software/dalo/commit/441cc5ca9a572f129da228324aae40ae73c6a9af))
* **git:** preserve non-commit object failures ([6e60196](https://github.com/sebastian-software/dalo/commit/6e601966949d884105a62432f93b8456e879f97c))
* **git:** restrict remote transport schemes ([7602d44](https://github.com/sebastian-software/dalo/commit/7602d4464bc6df62c3e4442c6010baaeba55f934))
* **hook:** reject dry-run dispatch ([08c5822](https://github.com/sebastian-software/dalo/commit/08c58229a740bb1d8266750be9c2d735e8773f1d))
* **instructions:** guide missing source packs ([ec20859](https://github.com/sebastian-software/dalo/commit/ec20859b3e4748f6c40e118133f7332666617318))
* **instructions:** migrate legacy pack metadata ([45f1993](https://github.com/sebastian-software/dalo/commit/45f199306ece64be9a93e842a48422948d606da5))
* **instructions:** migrate local legacy packs ([b791b7f](https://github.com/sebastian-software/dalo/commit/b791b7f921b649bd071bd87f5552f2fbfe4b8318))
* **instructions:** omit pack metadata from managed blocks ([1c90cbd](https://github.com/sebastian-software/dalo/commit/1c90cbde46484ef1fd684e067994459545f21997))
* **inventory:** bound aliases after tag properties ([616bcda](https://github.com/sebastian-software/dalo/commit/616bcda8ef527d8db1493d5438c37fc489010852))
* **inventory:** bound frontmatter YAML aliases ([727d605](https://github.com/sebastian-software/dalo/commit/727d6057f77cfb20bb687a893bdba054b70d1d57))
* **inventory:** classify frontmatter scalar tokens ([28f607a](https://github.com/sebastian-software/dalo/commit/28f607a9f2ab7599c4a83f160c52312601038c30))
* **inventory:** classify same-indent scalar continuations ([c8e40f1](https://github.com/sebastian-software/dalo/commit/c8e40f124d9084b93fd6b700e22df159aaff3ba5))
* **inventory:** count mapping key references ([08eaa79](https://github.com/sebastian-software/dalo/commit/08eaa79112680f351159756e9fbabe3f613aab21))
* **inventory:** guard nested sequence mapping keys ([2e7988c](https://github.com/sebastian-software/dalo/commit/2e7988c478b0a21b11307d75f8994bbb1070d0ea))
* **inventory:** handle multiline plain scalars ([61cc468](https://github.com/sebastian-software/dalo/commit/61cc46865b136d07e53bfd36d0473fe2a7379628))
* **inventory:** ignore literal sibling key indicators ([84a6e30](https://github.com/sebastian-software/dalo/commit/84a6e3033e8793dbee6df76e310884b2fe2ff8bd))
* **inventory:** preserve standalone anchor node starts ([354e9ab](https://github.com/sebastian-software/dalo/commit/354e9ab552b2b1cb8905884e7de939e951734c37))
* **inventory:** recognize quoted sibling keys ([6a50df9](https://github.com/sebastian-software/dalo/commit/6a50df9980d16e0c6dd2c06428df0bc4eb20bc10))
* keep degraded source plans consistent ([58442bd](https://github.com/sebastian-software/dalo/commit/58442bd08a2e36c5972d4929251d7b415a89aa19))
* **next:** ignore kept unmanaged skills ([5e23e36](https://github.com/sebastian-software/dalo/commit/5e23e36405b5248c1edfa9053f80d159ff50338b))
* preserve safe terminal error layout ([050a818](https://github.com/sebastian-software/dalo/commit/050a8183268e61163d4c00bd2c743b51f8a537a3))
* preserve terminal error compatibility ([f6bbb98](https://github.com/sebastian-software/dalo/commit/f6bbb98236f44cb5b928c77315a4986ddfb3d3a7))
* **resolve:** explain active owned link recreation ([8b1eb56](https://github.com/sebastian-software/dalo/commit/8b1eb56ee6c2ac87cad98e8f12f488fbc7f06b47))
* **resolve:** explain active owned link recreation ([1b654eb](https://github.com/sebastian-software/dalo/commit/1b654ebe27583228dc1e365732fa2ef0ee9712e2))
* **resolve:** quote approval remediation values ([b517f57](https://github.com/sebastian-software/dalo/commit/b517f5765b45830526e1a837735be4e3c6e62eb9))
* **resolve:** reject unmatched unkeep selectors ([a545393](https://github.com/sebastian-software/dalo/commit/a545393c03ea5bc1c316542de5b20d129bdd39eb))
* **sync:** enforce direct catalog pins ([93313a1](https://github.com/sebastian-software/dalo/commit/93313a1a23f3145e2ca88e2a2ddb9bc80f6f1271))
* **sync:** guard unrecorded relinks at apply time ([b98a5fa](https://github.com/sebastian-software/dalo/commit/b98a5fa602b6360b5e778c825b47577431ec3704))
* **sync:** preserve foreign store symlinks ([892c1a5](https://github.com/sebastian-software/dalo/commit/892c1a54806993e74521bd2db6954b0b28efe6c1))
* **sync:** withdraw revoked generated deliveries ([08e91d6](https://github.com/sebastian-software/dalo/commit/08e91d6c531309f750b2603dc2b4f76581e2ba60))
* **team:** clarify repository and revision errors ([ce765ae](https://github.com/sebastian-software/dalo/commit/ce765aea844cccf7e56b71243cbf4dc7e46478a8))
* **team:** guide manifest changes through git ([b44c8ca](https://github.com/sebastian-software/dalo/commit/b44c8ca987e3d951b0594d335b92069234dd4aa0))
* **team:** preserve public error contracts ([d4dcd26](https://github.com/sebastian-software/dalo/commit/d4dcd26585dd615f59bc2709e846a59d4f3165e1))
* **test:** make the git timeout termination test deterministic ([bff2b13](https://github.com/sebastian-software/dalo/commit/bff2b137f9586ab6bdc9f334f0f26692eafe1fcd))
* **test:** make the store-lock release test tolerate delayed unlock ([b0766ec](https://github.com/sebastian-software/dalo/commit/b0766ecdcc2d0c4c6c3b8472db7fea7e1b6f1794))

## [0.14.10](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.9...dalo-v0.14.10) (2026-09-01)


### Bug Fixes

* clarify catalog skill identifiers ([c2593b6](https://github.com/sebastian-software/dalo/commit/c2593b62cd10782614f2f1a948ec17452ee87bb4))
* **release:** make channel recovery idempotent ([f9afc93](https://github.com/sebastian-software/dalo/commit/f9afc9319144a426b025c130fd67cfbe7caf1a4c))
* **release:** recover legacy npm tags ([81e89c7](https://github.com/sebastian-software/dalo/commit/81e89c75f0fa893ed27426d8ebb0bd4eac31463c))
* **release:** resume staged draft publishes ([d156f30](https://github.com/sebastian-software/dalo/commit/d156f30b5d0f88629a64d6c2dfe8761cc7e961be))

## [0.14.9](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.8...dalo-v0.14.9) (2026-09-01)


### Performance Improvements

* make passive update checks nonblocking ([4e4d191](https://github.com/sebastian-software/dalo/commit/4e4d19144cdc32ce8001b5b1e6d1f2fad62f1aeb))

## [0.14.8](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.7...dalo-v0.14.8) (2026-09-01)


### Bug Fixes

* honor proxies in npm launcher ([e3318f0](https://github.com/sebastian-software/dalo/commit/e3318f08daae1b4f63783fda8bb2628e38e99fc6))

## [0.14.7](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.6...dalo-v0.14.7) (2026-09-01)


### Bug Fixes

* time out provider version probes ([ab8b0a4](https://github.com/sebastian-software/dalo/commit/ab8b0a4c203bb9b272d9753c93ea33be02cb6011))

## [0.14.6](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.5...dalo-v0.14.6) (2026-09-01)


### Bug Fixes

* simplify default store init hint ([8e18f4b](https://github.com/sebastian-software/dalo/commit/8e18f4bb23a8d78f7e906e3c4d5cb2b25a2b8318))

## [0.14.5](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.4...dalo-v0.14.5) (2026-09-01)


### Bug Fixes

* **npm:** retry transient release downloads ([7370c25](https://github.com/sebastian-software/dalo/commit/7370c2557cd8e30f4bef45452fb8e53370a82754))

## [0.14.4](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.3...dalo-v0.14.4) (2026-09-01)


### Bug Fixes

* **npm:** reject unsupported CPU architectures ([eac5924](https://github.com/sebastian-software/dalo/commit/eac59241bfc806352670cf0528ef9fb4682fc3a5))

## [0.14.3](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.2...dalo-v0.14.3) (2026-09-01)


### Bug Fixes

* **installer:** require HTTPS and TLS 1.2 ([c807ca2](https://github.com/sebastian-software/dalo/commit/c807ca23e94f35b5c4fa9ed081ccb4a76de75584))

## [0.14.2](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.1...dalo-v0.14.2) (2026-09-01)


### Bug Fixes

* **source:** report discovered skills after add ([bb09299](https://github.com/sebastian-software/dalo/commit/bb09299a895230e60ef4a43b2994374a51260e38))
* **sync:** clarify adopted skill conflicts ([e8dd948](https://github.com/sebastian-software/dalo/commit/e8dd948383166ca3ffdcf458c8a61c83bddc53ee))

## [0.14.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.14.0...dalo-v0.14.1) (2026-09-01)


### Bug Fixes

* **hooks:** preserve unowned empty sidecars ([d849613](https://github.com/sebastian-software/dalo/commit/d849613c4a6f43875666d1652d31024afb52007c))


### Performance Improvements

* **status:** cache source HEAD lookups ([6c161a6](https://github.com/sebastian-software/dalo/commit/6c161a6ff457cb01c00cb013d0ec7926fe0d8f13))

## [0.14.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.13.0...dalo-v0.14.0) (2026-09-01)


### Features

* **cli:** emphasize status output on TTY ([02089e9](https://github.com/sebastian-software/dalo/commit/02089e946c351e2e31379909aec7baf837a43c3f))
* **source:** add opt-in skill namespaces ([5610e5b](https://github.com/sebastian-software/dalo/commit/5610e5bda5a932215ca0f0676ca7c047fb5d460e))


### Bug Fixes

* **api:** preserve resolver and plan compatibility ([37a5dc7](https://github.com/sebastian-software/dalo/commit/37a5dc78b7136bc78e325286f92f1ecc42ee329a))
* **audit:** hash directory entries for cache reuse ([1a1cb5d](https://github.com/sebastian-software/dalo/commit/1a1cb5dd8e83429525a264606d543b095efba87e))
* **audit:** keep dry-run timestamps fresh ([3bb5c47](https://github.com/sebastian-software/dalo/commit/3bb5c47d6295de5a3ae163ccd98fea08dcc9238f))
* **audit:** preserve invalid cache path errors ([fe780a5](https://github.com/sebastian-software/dalo/commit/fe780a557ad3b74eab7c8cd8d811a7ce40389175))
* **audit:** rebuild unreadable report cache ([29a1d93](https://github.com/sebastian-software/dalo/commit/29a1d932c3406e872bcad3e736295c860413d0fc))
* **audit:** reuse compatible static reports ([df21376](https://github.com/sebastian-software/dalo/commit/df21376a54b3374be4ea53596151950d76f6700f))
* **audit:** scope cache fingerprint to static entries ([750de72](https://github.com/sebastian-software/dalo/commit/750de724fc262603f3612eb6573ed819c5761449))
* **audit:** skip unchanged report writes ([136c0ff](https://github.com/sebastian-software/dalo/commit/136c0ffbb62cbadd9e64b27112fcce069a320fa7))
* avoid residual child input files ([9af76db](https://github.com/sebastian-software/dalo/commit/9af76dba58c5bf4191ce93e62bd3a2aefc6a9696))
* clarify plugin help and plan usage ([e046d67](https://github.com/sebastian-software/dalo/commit/e046d67bbca5422ba61cf6ed3f4094116ad3da87))
* **cli:** compact repeated output paths ([2e357dc](https://github.com/sebastian-software/dalo/commit/2e357dc096783b34061e80084f3e37f9d69f7562))
* **delivery:** recheck source provenance before lock ([d8d7a87](https://github.com/sebastian-software/dalo/commit/d8d7a8776933eaa611bbf26f48914caf382a98b0))
* **delivery:** reject invalid approvals without panicking ([de08ef1](https://github.com/sebastian-software/dalo/commit/de08ef1aa8b271142c2db43be087b4914b2964dc))
* **doctor:** collapse inventory rendering guards ([065da3e](https://github.com/sebastian-software/dalo/commit/065da3e014da3121bb2d99d5162ca973d26bfedf))
* **doctor:** complete local mixed recovery ([94a3b97](https://github.com/sebastian-software/dalo/commit/94a3b9784dbb09634200ded8281d60157c74482a))
* **doctor:** group related findings ([f2520fa](https://github.com/sebastian-software/dalo/commit/f2520fa949cfa7c96d5dda73712fbe16a9cb0cf7))
* **doctor:** preserve lock recovery state ([183cb73](https://github.com/sebastian-software/dalo/commit/183cb73f4a0e0fc68004b39dc818bdded6818cf4))
* **doctor:** prioritize checkout access recovery ([306ef9c](https://github.com/sebastian-software/dalo/commit/306ef9c3849fe62a1e79676d234df2516650b3d3))
* **doctor:** provide actionable recovery remedies ([fdded55](https://github.com/sebastian-software/dalo/commit/fdded55e74debe23828a47c9df27aebd68087f9a))
* **doctor:** render structured inventory warnings ([6fc2ebd](https://github.com/sebastian-software/dalo/commit/6fc2ebded731da1bb159bef3ac87ad1c7a6935f4))
* **doctor:** surface failing check status ([288c70e](https://github.com/sebastian-software/dalo/commit/288c70e0015e65bb097000046a5f87bd9d3b5e71))
* **git:** allow local bundle clone sources ([ae53fed](https://github.com/sebastian-software/dalo/commit/ae53fed1e10c4be473ecb61ddfc326c32657b3ec))
* **hooks:** clean status output ([93e3e13](https://github.com/sebastian-software/dalo/commit/93e3e135417a5c38ac081a54dbc30fc1fb8fcd79))
* **hooks:** preserve public report shape ([2a2e3c1](https://github.com/sebastian-software/dalo/commit/2a2e3c113972407876076906c3bbe182a3000c14))
* **hooks:** preserve report diagnostics ([253fa07](https://github.com/sebastian-software/dalo/commit/253fa07b0c33f22e735cdfec2a9e77a3e9393c2d))
* **installer:** restrict cosign workflow identity ([a75f820](https://github.com/sebastian-software/dalo/commit/a75f820ef517b3a240fc4acb216c4b1824c5d6fd))
* **instructions:** atomically replace managed targets ([472be45](https://github.com/sebastian-software/dalo/commit/472be45e3ae258d3f827a8b065cdf15dc2c0f3f8))
* **instructions:** guard atomic replacement races ([040d24f](https://github.com/sebastian-software/dalo/commit/040d24ff11b350b069a0d402980a2c4ef143c0db))
* **instructions:** preserve replacement ownership ([5a73dcc](https://github.com/sebastian-software/dalo/commit/5a73dcc9b9bfcf1891fd9b25446a58638e942d52))
* **instructions:** retain concurrent rollback edits ([d938946](https://github.com/sebastian-software/dalo/commit/d938946575d07621a2747c63b3a2dcc008bbb696))
* **instructions:** retain failed rollback recovery ([bb048e2](https://github.com/sebastian-software/dalo/commit/bb048e2597811caad5c72b721929f936893510f6))
* **instructions:** retain unreadable rollback replacements ([6ba3ef2](https://github.com/sebastian-software/dalo/commit/6ba3ef20cd8987d560953e2f7c72c285dc8d4535))
* **inventory:** report unreadable skill files ([466587b](https://github.com/sebastian-software/dalo/commit/466587b15f01cca51e8f941b08115a41d893cf4f))
* **inventory:** traverse below invalid skill metadata ([729498f](https://github.com/sebastian-software/dalo/commit/729498f497dc5ce912a915458517f8bac126aaef))
* **next:** cover health blockers conservatively ([3a81672](https://github.com/sebastian-software/dalo/commit/3a8167282c062b74fd3b96dc93b4b2db3b2fe486))
* **next:** preserve approval guidance ([d449c3c](https://github.com/sebastian-software/dalo/commit/d449c3c6f4582d805d5f708f5da91e2a293a1c9f))
* **next:** report doctor errors ([88973e3](https://github.com/sebastian-software/dalo/commit/88973e3c2afd6ca102479933e7eadc56a1ab983f))
* **npm:** enforce package version synchronization ([e5ca7d0](https://github.com/sebastian-software/dalo/commit/e5ca7d034c9ae16ec2b8c6bcf278e33198a93d97))
* **plugin:** retain contracts through degraded sync ([748f236](https://github.com/sebastian-software/dalo/commit/748f236c9b0a4b15c1fefcc9559af47d2f1d2321))
* **plugin:** retain contracts when skill scans degrade ([2c7defb](https://github.com/sebastian-software/dalo/commit/2c7defb36a5a08e85edec44c1984572a99ff0bbf))
* prevent SIGPIPE from child stdin writes ([4191554](https://github.com/sebastian-software/dalo/commit/419155489041fa9f91a52266fa7d6071ecc1f286))
* **release:** publish artifacts atomically ([c7f1092](https://github.com/sebastian-software/dalo/commit/c7f1092af64ffcea4d1fe1b02c70fced821bcab2))
* **resolver:** propagate audit failures through namespaces ([ea3a2df](https://github.com/sebastian-software/dalo/commit/ea3a2dffcbcb3b9cb600c9f0d8c17c54f800e028))
* **source:** allow clearing local namespaces ([2e62ced](https://github.com/sebastian-software/dalo/commit/2e62ced96873c20f0f6fd8dffc9b6308416b8a72))
* **source:** clarify local git failures ([ab37b43](https://github.com/sebastian-software/dalo/commit/ab37b43a536a52d8f9162308de2c233659da18b3))
* **source:** guard local namespace changes ([96c73f3](https://github.com/sebastian-software/dalo/commit/96c73f3939712dbd427981561222b98b176768eb))
* **source:** isolate unreadable skills during inventory ([81b019c](https://github.com/sebastian-software/dalo/commit/81b019c5435485ed411910f9215e5755800c56cd))
* **source:** preserve error API ([d70a8d2](https://github.com/sebastian-software/dalo/commit/d70a8d2ebaff9c060ff943f9ea0a9ffa03fd4f60))
* **source:** preserve namespace materialization invariants ([5ad45e2](https://github.com/sebastian-software/dalo/commit/5ad45e2fd91a076776cce06720c9d62a09af16f5))
* **source:** surface inventory warnings ([55a514f](https://github.com/sebastian-software/dalo/commit/55a514f98c1d3bbb8f69290b0d1186212685d842))
* **status:** require leading path boundaries ([09b3af4](https://github.com/sebastian-software/dalo/commit/09b3af4a6674452adf3e55f1cd296902f16491fc))
* **sync:** preserve committed manifest state on rollback ([f1e4a6d](https://github.com/sebastian-software/dalo/commit/f1e4a6d0cb58c9b2cac66ea1ce648b6d718f32cd))


### Performance Improvements

* **audit:** reduce static scanner allocations ([0a7d736](https://github.com/sebastian-software/dalo/commit/0a7d736e6e28452ba71353722961f50917e4dca3))
* **audit:** reuse store config during scans ([da487e5](https://github.com/sebastian-software/dalo/commit/da487e584373b5d73d6e56bc177fa799c841519c))
* **delivery:** reuse verified generated output ([133d628](https://github.com/sebastian-software/dalo/commit/133d6285cf8a04c137449fc3850cbf2774158b17))
* **plugin:** reuse inventories for tool and hook status ([adf807d](https://github.com/sebastian-software/dalo/commit/adf807d9b37b557694b1c603b7e77da4cbe51165))
* **source:** fetch sources in parallel ([38c80c9](https://github.com/sebastian-software/dalo/commit/38c80c9573740befb2b6a12da93f884926c00141))

## [0.13.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.12.0...dalo-v0.13.0) (2026-08-18)


### Features

* add target-aware instruction fan-out ([32d1078](https://github.com/sebastian-software/dalo/commit/32d107830da8c8112a448a55b7b19b98221e3826))
* enable source-backed instruction packs ([b57f35f](https://github.com/sebastian-software/dalo/commit/b57f35f586aa7146c18fcb5a51d7c4388f986ebf))
* refresh active instruction packs during sync ([ee43759](https://github.com/sebastian-software/dalo/commit/ee4375921b7e821904eff45e8e710f38ea39a2d6))


### Bug Fixes

* honor instruction target overrides without home ([a72be4d](https://github.com/sebastian-software/dalo/commit/a72be4de20ea85bd71ceaee3661a2b3dd39809f5))
* reconcile manifest instruction removals ([f2484b9](https://github.com/sebastian-software/dalo/commit/f2484b9be42369ffd596a30672b1d81e5b6ec411))
* remove instruction packs with deleted sources ([1310921](https://github.com/sebastian-software/dalo/commit/1310921fd69d065727794fda48f86bbb153c3292))
* retain malformed instruction provenance ([1efb531](https://github.com/sebastian-software/dalo/commit/1efb531047659805bdeeb364a3e00f9c3bfe398f))

## [0.12.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.11.0...dalo-v0.12.0) (2026-08-17)


### Features

* add aggregated plugin review flow ([aaeec5e](https://github.com/sebastian-software/dalo/commit/aaeec5eb09bf9d493d119200ebfc5d60dd9ab90d))
* add content-addressed plugin tool trust ([aedb216](https://github.com/sebastian-software/dalo/commit/aedb2168fd45775e20d9493380a117d369c714ed))
* add provider-specific prebuilt skill delivery ([b52b46e](https://github.com/sebastian-software/dalo/commit/b52b46ee667713e2acd68d350b5964961e6e3515))
* define portable hook contracts ([01e9789](https://github.com/sebastian-software/dalo/commit/01e978984a8fbaa8a1148c1dd99ac72d571b55b1))
* **plugin:** add read-only target plan ([c46571c](https://github.com/sebastian-software/dalo/commit/c46571c2514ab7fc14ced250782900453a99d643))
* **plugin:** resolve passive portable plugins ([16201d7](https://github.com/sebastian-software/dalo/commit/16201d7f8ef096e3052f29e1cb91eb4a549b9bd7))
* project approved portable hooks ([067f6b9](https://github.com/sebastian-software/dalo/commit/067f6b92ce1749f68b86990315a9a09931641742))
* project portable plugins into native packages ([fc6b53e](https://github.com/sebastian-software/dalo/commit/fc6b53e4e4f7fd9c46957753b5f1045399093fc2))


### Bug Fixes

* bind plugin review staging and scope plan output ([b233bed](https://github.com/sebastian-software/dalo/commit/b233bedcfcfc4c0ee722e6e3626e0c32e1757316))
* bind provider audits to exact artifacts ([a6e14b0](https://github.com/sebastian-software/dalo/commit/a6e14b0a924689158055462c8598cd1ad0d44b1a))
* fail closed on provider audit boundaries ([b7ac019](https://github.com/sebastian-software/dalo/commit/b7ac019ceaf2a4281f91d6a83abc4eb2eeaac2fa))
* keep provider artifacts out of logical inventory diagnostics ([09f1b08](https://github.com/sebastian-software/dalo/commit/09f1b08040210b53f7f2dbd61b65b7a09977d7b1))

## [0.11.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.10.1...dalo-v0.11.0) (2026-07-23)


### Features

* add conflict repair guidance ([21663a6](https://github.com/sebastian-software/dalo/commit/21663a64b994347dd7991c8f1b431921a9f2d51e))
* add state-aware entry guidance ([7ea0312](https://github.com/sebastian-software/dalo/commit/7ea0312ff0fe828a9e087b0dcf31192c2cb3e2c4))
* add sync follow-up to resolution changes ([603de51](https://github.com/sebastian-software/dalo/commit/603de517f7f4a614f5626ba1882bb3d25b87dc51))


### Bug Fixes

* add agent approval lifecycle ([b8ec524](https://github.com/sebastian-software/dalo/commit/b8ec524dea35af2aefef2df061da66791dbe7034))
* avoid rewriting paths in recovery hints ([35d3026](https://github.com/sebastian-software/dalo/commit/35d3026ddae13a37e7c4036d684d3be312f1912c))
* avoid SIGPIPE for review provider input ([b09b491](https://github.com/sebastian-software/dalo/commit/b09b491e32cf5d52e3e4b8c493af51f854e47de1))
* block empty Claude tool allowlists ([261e4c6](https://github.com/sebastian-software/dalo/commit/261e4c65aea5aee319856296f583721ae8b31f2e))
* clarify agent compatibility reporting ([7b42232](https://github.com/sebastian-software/dalo/commit/7b422320824930f6c030d14ee83e5eccdb73c077))
* clarify dry-run output ([a460725](https://github.com/sebastian-software/dalo/commit/a460725e8b68ee6430cb1a8962830f28b9aa0583))
* clarify local skill path guidance ([15e32ef](https://github.com/sebastian-software/dalo/commit/15e32ef6de23a0b8fb454b866950df3fd9d4bf2c))
* detect repointed owned symlinks ([ef8f56a](https://github.com/sebastian-software/dalo/commit/ef8f56a31fc328c5a7b70ab01e42bf260e713d51))
* disclose skipped dry-run source refreshes ([0c3ad90](https://github.com/sebastian-software/dalo/commit/0c3ad9020591ae6b098317cba3948e2e784a65fc))
* exit cleanly on closed output pipes ([418a984](https://github.com/sebastian-software/dalo/commit/418a984c6dabc37377c80b8d73cc803e80193119))
* fail closed agent approval revocation ([544a45c](https://github.com/sebastian-software/dalo/commit/544a45c694701aa342bb307377b4b443efe6393a))
* guide catalog skill selection ([4a8e97f](https://github.com/sebastian-software/dalo/commit/4a8e97f648820bb0900283d2f2ef37c6f6d4e741))
* guide repairs for missing target paths ([a81c672](https://github.com/sebastian-software/dalo/commit/a81c672f82668749ef454e7ad2eb2ab448f6419a))
* keep catalog add reporting atomic ([1301e86](https://github.com/sebastian-software/dalo/commit/1301e86f699472a9565817b9b08cac567bfa4ab8))
* make target detection actionable ([d921e19](https://github.com/sebastian-software/dalo/commit/d921e1963127bf91993a2a3f55ee2341291ccd48))
* match privileged commands by token ([a31e3a5](https://github.com/sebastian-software/dalo/commit/a31e3a50d2b25debb96b120f582d7291c6008471))
* match recovery diagnostic layout ([6209771](https://github.com/sebastian-software/dalo/commit/62097712355a89b99b02fb4fdb83cdd39f914139))
* persist autosync state before enabling scheduler ([30774c8](https://github.com/sebastian-software/dalo/commit/30774c80e659dddd7437222ed92f3766de9fda5c))
* polish cli diagnostics and output ([712356a](https://github.com/sebastian-software/dalo/commit/712356aaadfdcfeca76eac7cdee6ee30778a6274))
* preserve custom stores in recovery hints ([33a4bc1](https://github.com/sebastian-software/dalo/commit/33a4bc17a61d55144a332e0bc9446e04bb25e138))
* preserve JSON errors with --yes ([ec1e713](https://github.com/sebastian-software/dalo/commit/ec1e713bd06619eee8a06e38fc84712c9ebdb4de))
* preserve PowerShell encoded flag detection ([6dee6e7](https://github.com/sebastian-software/dalo/commit/6dee6e700d3b1d1bc5d0a2acdb6a5da862d1320f))
* preserve recent crontab edits during autosync updates ([6ef2d5b](https://github.com/sebastian-software/dalo/commit/6ef2d5b05817bc1aeb9de2581cf0833925d9b440))
* reject invalid adopt destination folders ([3ffca6f](https://github.com/sebastian-software/dalo/commit/3ffca6f5e55e3686f8ceac3974d2bfaad97c88b1))
* remove phantom GitHub CLI doctor warnings ([1546c80](https://github.com/sebastian-software/dalo/commit/1546c80eaaed221051f6c37104d5cdcff7298eae))
* render update version with one prefix ([f67f94f](https://github.com/sebastian-software/dalo/commit/f67f94f5fe4bc25f50a8e46ae35d5ab31472c38f))
* report degraded source inventories in doctor ([84afdbb](https://github.com/sebastian-software/dalo/commit/84afdbbc3c8d98cbfbfccdc2b484373f279ee6c7))
* report ignored --yes flag ([b2b49e4](https://github.com/sebastian-software/dalo/commit/b2b49e467a2c29952fdb07de677be2ed15789457))
* reuse doctor source inventory scans ([34d574c](https://github.com/sebastian-software/dalo/commit/34d574caf57c102259083bcd14bd57dfc3c41717))
* scope conflict repair guidance ([dd8a6f3](https://github.com/sebastian-software/dalo/commit/dd8a6f3797029791703fdf7b654645caf3ce7178))
* suggest nearby unknown identifiers ([a315ffc](https://github.com/sebastian-software/dalo/commit/a315ffc4fb613874b9203570746bdcdf6781d190))
* support skills at source roots ([f18a851](https://github.com/sebastian-software/dalo/commit/f18a8511d51169ef8fabbf542a7cd43780d06583))
* surface solo skill onboarding paths ([115a8d0](https://github.com/sebastian-software/dalo/commit/115a8d0f5b52fbdfe05161f8ac10e9434b5f3f72))
* terminate git helper processes on timeout ([f0cb289](https://github.com/sebastian-software/dalo/commit/f0cb289888418af025fddb60b649a0f3f5eb3471))
* validate adoptable skill slots ([756f110](https://github.com/sebastian-software/dalo/commit/756f110d6a2292f0323355d0dd65ce3d3695ed3b))


### Performance Improvements

* skip SSH preflight for local git commands ([40fa05a](https://github.com/sebastian-software/dalo/commit/40fa05af56f63d7741c5d7941ecda3d66e21a73e))

## [0.10.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.10.0...dalo-v0.10.1) (2026-07-22)


### Bug Fixes

* close instruction target race windows ([a245f53](https://github.com/sebastian-software/dalo/commit/a245f537dd1617195cb5ec619d61d8dcf3ad4b2e))
* contain inventory symlinks and target rollback ([3b5fb93](https://github.com/sebastian-software/dalo/commit/3b5fb9313b8aec61ab502d77f8f71889183db713))
* harden adoption selectors and comparisons ([3d8958f](https://github.com/sebastian-software/dalo/commit/3d8958f4161a544e8a1364a8052fcb409c3fc181))
* make instruction target writes conditional ([3e93c0d](https://github.com/sebastian-software/dalo/commit/3e93c0deb7de5a2e776a8ebd7e6644058bf78ebf))
* protect instruction pack mutations ([42ee685](https://github.com/sebastian-software/dalo/commit/42ee685854b6c5b676fdc71d30386a0be9de138b))

## [0.10.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.9.2...dalo-v0.10.0) (2026-07-22)


### Features

* **agent:** add portable agent package foundation ([4b8973b](https://github.com/sebastian-software/dalo/commit/4b8973be2d5d1f6fe64136119286bf5379f11f0b))
* **audit:** rename reviewer selector ([1707f8f](https://github.com/sebastian-software/dalo/commit/1707f8fc9c7775d8d51cf2d964a69d6ea07e3f05))


### Bug Fixes

* harden portable agent previews ([cad182d](https://github.com/sebastian-software/dalo/commit/cad182deedcfd67b7b5c251b6790c2c4e2920379))
* harden team catalog updates ([5c641a5](https://github.com/sebastian-software/dalo/commit/5c641a5dd9de491b2871138d8275f5ac7a9c141a))
* keep catalog refresh consistent ([0255dc9](https://github.com/sebastian-software/dalo/commit/0255dc92b0142bc37c0221e7cc84b1a53b4cf1bc))
* satisfy strict clippy byte lint ([b8876e0](https://github.com/sebastian-software/dalo/commit/b8876e01d7f2ce978d1c844ba0de755aadb7f9e3))
* serialize catalog checks with advances ([b004792](https://github.com/sebastian-software/dalo/commit/b004792c52568d9d48477dbfd3dbaf819fdd6988))

## [0.9.2](https://github.com/sebastian-software/dalo/compare/dalo-v0.9.1...dalo-v0.9.2) (2026-07-20)


### Bug Fixes

* **approve:** allow revoking approvals for unresolvable sources/skills ([8ef27d1](https://github.com/sebastian-software/dalo/commit/8ef27d165aae849bf06374543aaacf521e433091))
* **approve:** point non-catalog sources at status for a missing skill ([8233153](https://github.com/sebastian-software/dalo/commit/8233153f20e175e7b4db81030a92e8d2d4e3d77a))
* **audit:** skip special files in the agent snapshot to avoid a hang ([69e45bf](https://github.com/sebastian-software/dalo/commit/69e45bf6bd9bcf4324247fae9f9a60d218a834c2))
* **autosync:** bound the append-only scheduler logs ([eaffa98](https://github.com/sebastian-software/dalo/commit/eaffa987b173c6e2151af4e3934fe21b274b4c59))
* **autosync:** force C locale for scheduler commands; root-safe test ([4e0663a](https://github.com/sebastian-software/dalo/commit/4e0663aa9e4f54c696c83c734fe0a280f15802b0))
* **autosync:** keep the tail bytes when a log line has no newline ([06065fa](https://github.com/sebastian-software/dalo/commit/06065fae4282eacee63b0ce02e4434cbfd40130d))
* **autosync:** validate scheduler artifact count to prevent a panic ([d412c21](https://github.com/sebastian-software/dalo/commit/d412c21f9077ff031d3afdc0a988d9b3cb78f9b6))
* **catalog:** clean up SHA-256 (64-char) staging worktrees ([36bfc3e](https://github.com/sebastian-software/dalo/commit/36bfc3e9a4ca08eec9166038c1836783aa13cac4))
* **cli:** report audit/state blocks without the "check failed:" prefix ([5ea5bbc](https://github.com/sebastian-software/dalo/commit/5ea5bbc85c663532032405875793db0699af4fc4))
* **doctor:** distinguish an unreadable source checkout from a missing one ([732e394](https://github.com/sebastian-software/dalo/commit/732e3940602a1bcbffcd404eda5d5f0efa700bca))
* **doctor:** report missing sources and use runnable next_command hints ([43b91c5](https://github.com/sebastian-software/dalo/commit/43b91c54cec509c8d680516b6ec77b4206434cf2))
* **doctor:** run resolution checks even when the lock is corrupt ([db18b2f](https://github.com/sebastian-software/dalo/commit/db18b2f9725213c73249782d5f870f9a0753db95))
* **doctor:** run the security-audit gate so doctor matches status/sync ([d370453](https://github.com/sebastian-software/dalo/commit/d37045375b1c9d50c0dd94eaadbb6faef26f025c))
* **git:** ignore untracked files when checking source dirtiness ([142a285](https://github.com/sebastian-software/dalo/commit/142a285d4b45e46787750692a83c95bc773e05a7))
* **git:** reject Git revision expressions as manifest pins ([de51028](https://github.com/sebastian-software/dalo/commit/de51028c1a7385e17a5110604b00f97d31322932))
* **resolver:** clarify the blocked-winner alternate hint wording ([90efbc4](https://github.com/sebastian-software/dalo/commit/90efbc4925a5bbea196bc710e2e1ab8636426aaf))
* **resolver:** disclose an equal-priority tie in the shadow message ([5a1ee36](https://github.com/sebastian-software/dalo/commit/5a1ee36763f26d1e8b15d24106b49035ac1487cc))
* **resolver:** surface an approved alternate when a slot's winner is blocked ([3e0a88f](https://github.com/sebastian-software/dalo/commit/3e0a88f7b197b75fcc749240e4d7a16d3ecd4a7c))
* **team:** validate catalog version during manifest validation ([3a242b3](https://github.com/sebastian-software/dalo/commit/3a242b33f5abf6b6e6fa973deb48101af47b4483))

## [0.9.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.9.0...dalo-v0.9.1) (2026-07-18)


### Bug Fixes

* **autosync:** explain disabled state, flag interrupted runs, bound logs ([98c9f90](https://github.com/sebastian-software/dalo/commit/98c9f908d745f49b065853ae608467178d2247b1)), closes [#364](https://github.com/sebastian-software/dalo/issues/364)
* **autosync:** gate the stale-run status hint on installed ([8a9dc7f](https://github.com/sebastian-software/dalo/commit/8a9dc7fc793cfba33617ca203d8eac97829c83e5))
* clarify legacy namespace migration ([eec4202](https://github.com/sebastian-software/dalo/commit/eec42021380c79fb75452cd13d2a570edf2c4d94))
* disambiguate team catalog source ids ([e398cce](https://github.com/sebastian-software/dalo/commit/e398cce199254cad79d9ca5da0461c963ae6c50b))
* **doctor:** stop dead-end hints for missing store files; align docs ([9b416dc](https://github.com/sebastian-software/dalo/commit/9b416dc1f9cbface496cb67794b6b316c198e7a3)), closes [#366](https://github.com/sebastian-software/dalo/issues/366)
* emit valid systemd autosync log targets ([97d3a94](https://github.com/sebastian-software/dalo/commit/97d3a9403a62cdeb4e901cd60f0b343bd9eba13d))
* **error:** stop labeling plain state errors as "check failed" ([a05d616](https://github.com/sebastian-software/dalo/commit/a05d6168f1480808bb1819b6234af72540383932)), closes [#362](https://github.com/sebastian-software/dalo/issues/362)
* keep autosync executable paths stable ([5d8b8c2](https://github.com/sebastian-software/dalo/commit/5d8b8c227711ba8eff5325a14619515cf68db07c))
* narrow autosync path guards ([a4010cf](https://github.com/sebastian-software/dalo/commit/a4010cf2527e3fcfe077c5cd8c07f6b5e159a562))
* preserve systemd autosync log paths ([bd22b24](https://github.com/sebastian-software/dalo/commit/bd22b2467ba90e49c0cb1a00e1a3c53a1fbd65ba))
* preserve unreadable autosync metadata ([1cd383a](https://github.com/sebastian-software/dalo/commit/1cd383ac8ed3e3a37b6981f7c0f9d4c178e1cbf6))
* recover corrupt autosync install state ([4418a4b](https://github.com/sebastian-software/dalo/commit/4418a4b4bd9cad4e3578470a9434641278655fba))
* **site:** surface autosync on the homepage; align quickstart video ([b411fcf](https://github.com/sebastian-software/dalo/commit/b411fcff8bdd731b178137e800c2ebbc8c290fd3)), closes [#367](https://github.com/sebastian-software/dalo/issues/367)
* **team:** cap manifest reads, label staging debris, document inert --store ([17bf5f0](https://github.com/sebastian-software/dalo/commit/17bf5f0778bb620506479519c6aee618517d3b75)), closes [#365](https://github.com/sebastian-software/dalo/issues/365)

## [0.9.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.8.2...dalo-v0.9.0) (2026-07-17)


### Features

* add installable scheduled autosync ([34603de](https://github.com/sebastian-software/dalo/commit/34603de7603fcbc5f86e84f79ef1a67a1b9c5c32))
* add reviewed catalog pin advancement ([04e01ed](https://github.com/sebastian-software/dalo/commit/04e01ed717a1cc79cec40a98514b885cb1165c54))
* add team manifest management CLI ([24fd25d](https://github.com/sebastian-software/dalo/commit/24fd25db5c539f7216471be8b946a334ec1f6e2a))
* compose team catalog manifests ([7116618](https://github.com/sebastian-software/dalo/commit/71166185f8afdb74860b2e9cbd72f71b3780fd64))
* replace quickstart asciicast with MP4 video ([fcc1440](https://github.com/sebastian-software/dalo/commit/fcc1440c3a571fe7bda6357ecf7236fcfb407f19))


### Bug Fixes

* distinguish invalid CLI arguments ([b503c6e](https://github.com/sebastian-software/dalo/commit/b503c6e21152366125f02f5f3843ee3cb1c831d1))
* polish CLI guidance and output ([b5e1d13](https://github.com/sebastian-software/dalo/commit/b5e1d13e56a5b78ffb6bdb923732c8be8e8d53bf))
* preserve team manifest diagnostics ([78dbe61](https://github.com/sebastian-software/dalo/commit/78dbe61175943ffefe7bdb529813280d04cf8900))
* report catalog selection mutations ([78aed48](https://github.com/sebastian-software/dalo/commit/78aed480c3a3af47a77f921412195f565b9f99fd))
* report exact status check reasons ([4f592b5](https://github.com/sebastian-software/dalo/commit/4f592b51f4ad417cd4ff5d299ebb9d78013fbf30))

## [0.8.2](https://github.com/sebastian-software/dalo/compare/dalo-v0.8.1...dalo-v0.8.2) (2026-07-15)


### Bug Fixes

* **audit:** block persistence and privileged execution ([954e3b3](https://github.com/sebastian-software/dalo/commit/954e3b3f0f61a5b7ab477e0eb2cfca7c41696ce0))
* **audit:** cover privilege escalation variants ([7fc21d5](https://github.com/sebastian-software/dalo/commit/7fc21d5c42aa643fab40f049cad78caa21259132))
* **audit:** make agent reviews non-authoritative ([e3436e3](https://github.com/sebastian-software/dalo/commit/e3436e36236dbdab7255dc8ff5a92a559e3fa841))
* **release:** harden update distribution edges ([1f1ef60](https://github.com/sebastian-software/dalo/commit/1f1ef609bfa279affb48ce6530a2916889d8a9fe))
* **status:** surface sync blockers ([f560564](https://github.com/sebastian-software/dalo/commit/f560564aca2345ccc9dccfe01bfbee9f462059e6))

## [0.8.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.8.0...dalo-v0.8.1) (2026-07-14)


### Bug Fixes

* isolate catalog and target recovery ([a6abf9f](https://github.com/sebastian-software/dalo/commit/a6abf9f8a7935519e7989795740441c3ac8a9d43))

## [0.8.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.7.2...dalo-v0.8.0) (2026-07-14)


### Features

* add Homebrew tap release integration ([54d7149](https://github.com/sebastian-software/dalo/commit/54d7149ee6254f4ffd6e14325329422887cfde8f))
* add platform-aware install picker ([66cdaa8](https://github.com/sebastian-software/dalo/commit/66cdaa81c5c549acb232082fc27e80f81b2099ed))


### Bug Fixes

* close catalog drift integrity gaps ([7be72d1](https://github.com/sebastian-software/dalo/commit/7be72d134af5083240d647da8cbb13dec52d311b))
* document degraded source recovery ([eb630c6](https://github.com/sebastian-software/dalo/commit/eb630c6d905406ef05eca4051d867eed0d1f090f))
* enforce required closure at link time ([24fbfd2](https://github.com/sebastian-software/dalo/commit/24fbfd27bc8f30ec02686277de72a5f4fb61351d))
* harden install picker fallbacks ([96f7e8e](https://github.com/sebastian-software/dalo/commit/96f7e8eab76e7e5bc41504aa2655869729f9f399))
* improve CLI help accuracy ([c01fcb1](https://github.com/sebastian-software/dalo/commit/c01fcb1c720a540a85230ca17cc279373e181a6c))
* make npm launcher offline resilient ([5799fd1](https://github.com/sebastian-software/dalo/commit/5799fd147b7571f2d742972ecedc72ae19f724e0))
* make state and keep protection resilient ([61d0fc8](https://github.com/sebastian-software/dalo/commit/61d0fc84856323ae2c47aae3c63c476931b24aa9))
* migrate every catalog lock inventory ([fbad9e3](https://github.com/sebastian-software/dalo/commit/fbad9e35268e0eeda08dc4089abd8b26cd48ea58))
* order cached prereleases by semver ([78b8716](https://github.com/sebastian-software/dalo/commit/78b8716e092c57b70f1185a91a43598fa1d016cf))
* preserve additive state fields on rewrite ([6386824](https://github.com/sebastian-software/dalo/commit/6386824bde36c4de3a38befd82b19f7a9df038e2))
* preserve moved target metadata ([3c74374](https://github.com/sebastian-software/dalo/commit/3c743744d13118b10b2a0f21dba3d1d058407c3b))
* preserve no-script picker fallback ([b571091](https://github.com/sebastian-software/dalo/commit/b571091963bf6678370781ef9eb5337d71d6e22e))
* reject lossy state metadata merges ([e572d1b](https://github.com/sebastian-software/dalo/commit/e572d1b10009fdd299e5e984e86ce9c2630e33cd))
* scope link conflicts per target ([e440b09](https://github.com/sebastian-software/dalo/commit/e440b09d676b97112a47d72053143b8d23feead0))
* support legacy release tags in tap dispatch ([a81444f](https://github.com/sebastian-software/dalo/commit/a81444f41d53e1ddbc3e3f39f9f3eaee34ba3ace))

## [0.7.2](https://github.com/sebastian-software/dalo/compare/dalo-v0.7.1...dalo-v0.7.2) (2026-07-14)


### Bug Fixes

* **deps:** update googleapis/release-please-action action to v5 ([bebd02f](https://github.com/sebastian-software/dalo/commit/bebd02ffd59499c3b00294ded737e99d27303a34))
* harden inventory scanning ([befecb0](https://github.com/sebastian-software/dalo/commit/befecb04dd9554649a6c0048494cd6375cb661ca))
* harden source lifecycle recovery ([2ac9b1f](https://github.com/sebastian-software/dalo/commit/2ac9b1f2b6ff047953f6e45870a4241a7fec7002))
* make recovery hints actionable ([7eb5bea](https://github.com/sebastian-software/dalo/commit/7eb5beaeb58b27e2efb5b92024e1925e08251f53))
* prefer existing local source paths ([9227751](https://github.com/sebastian-software/dalo/commit/9227751335fe0f6667347a183737051d00ab23c0))
* preserve valid inventory paths ([a3c558a](https://github.com/sebastian-software/dalo/commit/a3c558a44ee02a81f47edc61d6fa9cd50130b44d))
* quote recovery paths safely ([4e9ce40](https://github.com/sebastian-software/dalo/commit/4e9ce40dfaba08343000274322d8aadc963c1abe))
* surface actionable sync diagnostics ([45f270e](https://github.com/sebastian-software/dalo/commit/45f270e5d9851802c87bfb80d880b82b74684bc1))

## [0.7.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.7.0...dalo-v0.7.1) (2026-07-13)


### Bug Fixes

* **deps:** update rust crate clap_mangen to 0.3 ([40fdb3d](https://github.com/sebastian-software/dalo/commit/40fdb3db2704a764dcf1a73b75642bc1a2b14432))
* **deps:** update rust crate sha2 to 0.11 ([906da18](https://github.com/sebastian-software/dalo/commit/906da188c81d07b2a4b6229ee09fd65cacd1d460))
* **deps:** update sigstore/cosign-installer action to v4.1.2 ([09fa5ad](https://github.com/sebastian-software/dalo/commit/09fa5ad5bdb8ff0c567d5c57281061e4cd990f4b))
* harden sync recovery paths ([c0bad4a](https://github.com/sebastian-software/dalo/commit/c0bad4a8034b8569fe1c0c095b5922f4498b6eef))
* preserve recovery state on sync failure ([30aa383](https://github.com/sebastian-software/dalo/commit/30aa383edd2b25b7226c9b7fd5531fb7255b8b3d))

## [0.7.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.6.1...dalo-v0.7.0) (2026-07-13)


### Features

* add transactional source removal ([fa3dc6c](https://github.com/sebastian-software/dalo/commit/fa3dc6c5238951d3bf7730a21f39fd867205c801))
* improve approvals and CI checks ([6828288](https://github.com/sebastian-software/dalo/commit/6828288ccc15d406c189eaee7b497d9e527692d3))
* improve CLI status automation ([51a0012](https://github.com/sebastian-software/dalo/commit/51a0012a1e8885dd84b54432cff8af3c7a29df49))


### Bug Fixes

* address open bug reports ([2fdca9c](https://github.com/sebastian-software/dalo/commit/2fdca9c2233aae245ddd51a89bd3921bf81c45e9))
* harden site onboarding ([fe62253](https://github.com/sebastian-software/dalo/commit/fe62253fb9d255c526a90fd005a088490ad39928))
* initialize quickstart player ([8ee4fad](https://github.com/sebastian-software/dalo/commit/8ee4fad39c064d51299969e239d65923bffa7cfb))
* **inventory:** parse frontmatter with yaml_serde ([8776551](https://github.com/sebastian-software/dalo/commit/8776551110886c54fbfd09d000fc66f68b0be68d))
* publish npm package with trusted publishing ([92a53da](https://github.com/sebastian-software/dalo/commit/92a53da0f3e6b094ab0b1b9989d5c4fcd0a1fb96))
* rename npm launcher to getdalo ([77f80e1](https://github.com/sebastian-software/dalo/commit/77f80e1fab6e91d548e9e73f0e3256890c285daa))
* satisfy clippy rollback check ([14b85f1](https://github.com/sebastian-software/dalo/commit/14b85f1a3a9761155fd35fd731501362e74396dd))

## [0.6.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.6.0...dalo-v0.6.1) (2026-07-13)


### Bug Fixes

* **installer:** make cosign optional ([a950484](https://github.com/sebastian-software/dalo/commit/a9504847d818a1e46d4e520fcb3de1b11666a6b7))
* **release:** use organization release token ([6e98eab](https://github.com/sebastian-software/dalo/commit/6e98eab6e9e0ebed26e03435b173934548659d31))

## [0.6.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.5.0...dalo-v0.6.0) (2026-07-10)


### ⚠ BREAKING CHANGES

* require explicit approval for catalog skills

### Features

* **npm:** add the cross-platform dalo wrapper package ([500475f](https://github.com/sebastian-software/dalo/commit/500475fd29303f7970357d4d1c8680bb0fc19b53))


### Bug Fixes

* **catalog:** support newer clippy byte-string lint ([ac7848a](https://github.com/sebastian-software/dalo/commit/ac7848a18a247a5c3c7d7513652a3cd3bc1dbdd7))
* **cli:** update repair guidance for verified ownership ([bf7ba47](https://github.com/sebastian-software/dalo/commit/bf7ba47351eecc6e6756057579a1eb8c36ef798b))
* **git:** keep URL redaction lint-clean ([06c8767](https://github.com/sebastian-software/dalo/commit/06c87679eb0f1fdb4b6c9a946f7ed974a1688043))
* **git:** redact credentials from remote URLs ([779bac5](https://github.com/sebastian-software/dalo/commit/779bac5b1206270befea1b29e14d9a1a7d6c52ed))
* **installer:** create a private temporary directory ([f26f5e0](https://github.com/sebastian-software/dalo/commit/f26f5e03aa25b0de077ff711709de6d7e1576e5f))
* **lock:** fail closed on unreadable user locks ([11efa81](https://github.com/sebastian-software/dalo/commit/11efa81293fd3e14f47e71e73d6cb638ca5e7300))
* require explicit approval for catalog skills ([098805c](https://github.com/sebastian-software/dalo/commit/098805c2e7566015e1342e34a41121f958e994dd))
* **resolve:** remove only verified owned symlinks ([fc68b3a](https://github.com/sebastian-software/dalo/commit/fc68b3aed89e86c28aedf383ae1faaeb8ac21d75))
* **schema:** validate persisted schemas consistently ([43315e9](https://github.com/sebastian-software/dalo/commit/43315e9c5bf9b61d10299f478713cae0a0f69d5f))
* **security:** scope owner approvals to source provenance ([1f93cc6](https://github.com/sebastian-software/dalo/commit/1f93cc685a78371db3114bf45140edbedd38cf18))
* **state:** make instruction-pack writes recoverable ([23d92ae](https://github.com/sebastian-software/dalo/commit/23d92aec9aa2d0dcc32d7cf255ecfcdc747c3632))


### Performance Improvements

* **catalog:** hash selected catalog content lazily ([11a5c5b](https://github.com/sebastian-software/dalo/commit/11a5c5bc284497468c1cf724f0b5e1ed59b36ba1))
* **git:** remove the polling floor for short commands ([99c86bc](https://github.com/sebastian-software/dalo/commit/99c86bc25725cd2cf0e37d51f577cf2d2225d8fc))

## [0.5.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.4.1...dalo-v0.5.0) (2026-07-05)


### Features

* **cli:** color terminal diagnostics ([e7c7286](https://github.com/sebastian-software/dalo/commit/e7c72866f343ca4549f98e240d9156d4d882d639))
* **cli:** improve first-run guidance ([cbecf4d](https://github.com/sebastian-software/dalo/commit/cbecf4d2d42f718e6c8a33440f8997e175301e43))


### Bug Fixes

* **cli:** hide internal git invocation details ([b74c676](https://github.com/sebastian-software/dalo/commit/b74c67648e8b625644608c2eba7b819966f78044))
* **git:** humanize network failures ([14c894e](https://github.com/sebastian-software/dalo/commit/14c894e87496fe3cf97cd48ce1d4664df1d57b02))

## [0.4.1](https://github.com/sebastian-software/dalo/compare/dalo-v0.4.0...dalo-v0.4.1) (2026-07-05)


### Bug Fixes

* **catalog:** rehash legacy source locks ([b1a5a7b](https://github.com/sebastian-software/dalo/commit/b1a5a7b9972f55822e09688e65795397e49020f4))
* **git:** harden clone and ssh handling ([cb51533](https://github.com/sebastian-software/dalo/commit/cb5153365784154af4bc60a97b1b960c077b4ba2))
* **init:** acquire store lock before repair ([194390d](https://github.com/sebastian-software/dalo/commit/194390d8d519daae2271a7778209ee8f59578f03))
* **instructions:** handle legacy relative targets ([97b9a76](https://github.com/sebastian-software/dalo/commit/97b9a760a0e7b760463b7098209b09bfb9ebed17))
* **instructions:** preserve target links and modes ([bc817b5](https://github.com/sebastian-software/dalo/commit/bc817b5d175afa7a2b292b5ef7f8c8d88f4c6e65))
* **inventory:** remove serde_yaml frontmatter parsing ([ac630f9](https://github.com/sebastian-software/dalo/commit/ac630f9b0b875fb76c92b02ef962935d14c2ec08))
* **recovery:** polish repair edge cases ([b26dd67](https://github.com/sebastian-software/dalo/commit/b26dd67c4432885434110483b88a561a34a6a974))
* **sync:** preserve links on partial source scans ([66eea6f](https://github.com/sebastian-software/dalo/commit/66eea6ff097a39d2d98b6823e9a28565450d6f99))
* **upgrade:** preserve legacy approval and slot states ([eb48ebc](https://github.com/sebastian-software/dalo/commit/eb48ebc5ef59dc1a90ee7a45913c5e348b1e2ba3))

## [0.4.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.3.0...dalo-v0.4.0) (2026-07-05)


### Features

* ship completions and man page ([c06ea4f](https://github.com/sebastian-software/dalo/commit/c06ea4f8a040ea6d50676f54f618c63560978a24))


### Bug Fixes

* **adopt:** prefer slot selectors over cwd paths ([37df5a0](https://github.com/sebastian-software/dalo/commit/37df5a05bce902c84338b5ec4fe8c4cfce2e64ea))
* **adopt:** replace originals through rollback backup ([9d4d2e7](https://github.com/sebastian-software/dalo/commit/9d4d2e78db7d5d61202c0997d52341ed9ad0749e))
* **cli:** honor dry-run for mutating commands ([b1de032](https://github.com/sebastian-software/dalo/commit/b1de032430a34e879d8670433723b2d5ef1c9edf))
* **cli:** make adopt replacement explicit ([695fa42](https://github.com/sebastian-software/dalo/commit/695fa4242f390847058342be93ef96de9432a71a))
* define portable skill slot names ([94ce2f8](https://github.com/sebastian-software/dalo/commit/94ce2f8b54b1eb5069b2094f63acc35cdceb48ba))
* **git:** disable prompts and time out commands ([65f5f6e](https://github.com/sebastian-software/dalo/commit/65f5f6ee29409832f7d46a851a4fdd01f0968c55))
* harden core polish paths ([60b100c](https://github.com/sebastian-software/dalo/commit/60b100c703df726d958e5d17f56ad91b6bb2c781))
* **instructions:** reject managed marker injection ([d3c688d](https://github.com/sebastian-software/dalo/commit/d3c688d86e5a86a5290747d1b2fef83f58afab84))
* **instructions:** write target files atomically ([ee1a5cd](https://github.com/sebastian-software/dalo/commit/ee1a5cd2a2d678ce3a91eefc929489082de425b5))
* **paths:** normalize store and link targets ([b435ff4](https://github.com/sebastian-software/dalo/commit/b435ff4bbf616f08b2c2a3c6e32e99666936aa13))
* preserve instruction targets and line endings ([3085876](https://github.com/sebastian-software/dalo/commit/3085876971ce307420d09b4ed38d680719dec7cc))
* **resolve:** forget real-entry owned records ([cf6dc58](https://github.com/sebastian-software/dalo/commit/cf6dc580e849dc3192588a8e265605ea1560d302))
* **resolver:** block shadowed source requirements ([f25fad1](https://github.com/sebastian-software/dalo/commit/f25fad1ed7bcd13c56393836d17a2338bfa9d034))
* **resolver:** scope skill approvals by source ([5123825](https://github.com/sebastian-software/dalo/commit/51238257cd3e9105917ef598108a992570e305c8))
* reuse catalog snapshots during select ([0baf2d4](https://github.com/sebastian-software/dalo/commit/0baf2d48c415fa3663348549ac03e142e0d7b571))
* reuse sync resolution for lock writing ([b1dbe2b](https://github.com/sebastian-software/dalo/commit/b1dbe2b84235d13592246fcd06797cbbc321227c))
* **status:** report instruction block drift ([f429760](https://github.com/sebastian-software/dalo/commit/f429760438ee7e5b734b587b03b7d8db1931ee96))
* **status:** show all pending candidates ([798f909](https://github.com/sebastian-software/dalo/commit/798f909317ec633034c2c3479c0a500851282045))
* **store:** fsync writes and repair corrupt state ([64a5318](https://github.com/sebastian-software/dalo/commit/64a5318939cabe2cf2e95bf107437b0c19f0685a))
* **store:** use advisory file lock ([396c580](https://github.com/sebastian-software/dalo/commit/396c580020659bc46aec667a738e0b93d60bbb83))
* **sync:** block skipped materialize links ([6aad17c](https://github.com/sebastian-software/dalo/commit/6aad17cb7737fed7e4895f4feb5ed0adc963320a))
* **sync:** preserve foreign recorded symlinks ([22b166b](https://github.com/sebastian-software/dalo/commit/22b166b606d4b797574b579e28c0d1350f286f82))
* **sync:** preserve links when source scans degrade ([cbf87b4](https://github.com/sebastian-software/dalo/commit/cbf87b4a53ee49aed1affe97e2d9e05ecb837199))
* **sync:** recover unrecorded store symlinks ([9c17b00](https://github.com/sebastian-software/dalo/commit/9c17b00ad9ed6341481b2a23e7a1ef44e9dcb8b2))
* **sync:** respect source update policy ([5869009](https://github.com/sebastian-software/dalo/commit/5869009b1ad3fcb89bd15969ffbdc5e72bbbc0d4))

## [0.3.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.2.0...dalo-v0.3.0) (2026-06-29)


### Features

* add catalog sources with inspect and select (M11) ([aca74db](https://github.com/sebastian-software/dalo/commit/aca74dbb4471a4b0a305a74e1bd8b4b227dc22cc))
* detect catalog drift with a read-only refresh check (M12) ([3a8a576](https://github.com/sebastian-software/dalo/commit/3a8a576cfdccb93eb6bce5230e6efb91527becaa))
* discover instruction packs and warn on topic overlap (M15) ([a0e6460](https://github.com/sebastian-software/dalo/commit/a0e64603d6b221b1dcde881d0196c4b10edb01c6))
* expand and preflight same-catalog required closures (M13) ([4269132](https://github.com/sebastian-software/dalo/commit/426913261da5926e0ff6e69d343e9275507e2ee0))
* render instruction packs into managed blocks (M14) ([b758ef2](https://github.com/sebastian-software/dalo/commit/b758ef26942f57d0504ec1bedad0b097c02cd97d))


### Bug Fixes

* harden V1.1 catalog and instruction edge cases ([fcfdbcb](https://github.com/sebastian-software/dalo/commit/fcfdbcb1b22b36097155587cdb810d3f759b1cdf))

## [0.2.0](https://github.com/sebastian-software/dalo/compare/dalo-v0.1.0...dalo-v0.2.0) (2026-06-25)


### Features

* add doctor diagnostics ([d4e3718](https://github.com/sebastian-software/dalo/commit/d4e37187196a0d8bba1b904b7778d251412fdf18))
* add skill inventory scanner ([4864311](https://github.com/sebastian-software/dalo/commit/4864311f44c64b45d128fb602a062478f5b76305))
* add target registry commands ([b53ff1a](https://github.com/sebastian-software/dalo/commit/b53ff1a294675e2829cd11c34df2ef835233e47f))
* add team source git safety ([d538592](https://github.com/sebastian-software/dalo/commit/d538592c63d19436843f44994273b6990b768b1b))
* adopt unmanaged skills ([c0aa4b1](https://github.com/sebastian-software/dalo/commit/c0aa4b1e5ec936941ffabd4f244f94aea2f1d5da))
* implement resolver status ([824a86a](https://github.com/sebastian-software/dalo/commit/824a86ad50bcf62af8d3a5a3aba981228975f871))
* implement store init ([c494169](https://github.com/sebastian-software/dalo/commit/c4941698339d0fa044ac85b8741653583d9f1909))
* implement trusted-source approval ([#20](https://github.com/sebastian-software/dalo/issues/20)) ([3eef780](https://github.com/sebastian-software/dalo/commit/3eef7806a1317dddd8262f54f96774a05ed43974))
* materialize local sync ([b919a8a](https://github.com/sebastian-software/dalo/commit/b919a8adc08098f9316d6a1441da8e35c2883a6d))
* persist resolved user lock ([34c715b](https://github.com/sebastian-software/dalo/commit/34c715b46ff5dbf0aa7935572868c8536bc38057))
* scaffold rust cli project ([6be3512](https://github.com/sebastian-software/dalo/commit/6be351218930d27ad9b91bb5f1c3501864460ee6))


### Bug Fixes

* guard adopt --yes against an unrelated pre-existing local skill ([01dc4ab](https://github.com/sebastian-software/dalo/commit/01dc4abd825e8e3d677fbe3641ab13c510126320))
* harden filesystem and git-clone safety ([#1](https://github.com/sebastian-software/dalo/issues/1)) ([be7d3ea](https://github.com/sebastian-software/dalo/commit/be7d3ea2d34b737e86006b7b3f28851f4e5a96ac))
* harden parsing, platform declaration, and error context ([#3](https://github.com/sebastian-software/dalo/issues/3)) ([73ded07](https://github.com/sebastian-software/dalo/commit/73ded07e9bcb5e44b4309bf1a09d039c0fa3ad32))
* make global CLI flags honest ([#2](https://github.com/sebastian-software/dalo/issues/2)) ([0c4af26](https://github.com/sebastian-software/dalo/commit/0c4af2659d7cbf74387bf1cc31ccb86bdc36b418))
* protect local override and fix shared-target id mapping ([#18](https://github.com/sebastian-software/dalo/issues/18)) ([433d1b9](https://github.com/sebastian-software/dalo/commit/433d1b94f7b911aff6e4899a333f62fcabaabc75))
* repair the two-step adopt flow ([#30](https://github.com/sebastian-software/dalo/issues/30)) ([df77575](https://github.com/sebastian-software/dalo/commit/df7757560b8170a204cf662b729f137137f0ea2a))
* self-heal materialization_dirs for pre-existing stores ([#29](https://github.com/sebastian-software/dalo/issues/29)) ([3023373](https://github.com/sebastian-software/dalo/commit/30233730ef92956cb336e642b118e55c30abf2de))
* store lock, schema validation, adopt path, source cleanup ([#19](https://github.com/sebastian-software/dalo/issues/19)) ([bf0be84](https://github.com/sebastian-software/dalo/commit/bf0be844ccbf8540e40d11764a44397a7df9a25d))
* validate source ids and folder slot names ([#17](https://github.com/sebastian-software/dalo/issues/17)) ([bf9131f](https://github.com/sebastian-software/dalo/commit/bf9131f1782a501e712d4fff34dc875d3835011b))
