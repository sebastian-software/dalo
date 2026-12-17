# Dalo Site

`dalo.sh` is hand-written HTML, CSS, and JavaScript: `index.html` is the
landing page, `install.md`, `install.sh`, and `llms.txt` are served as-is,
`docs/` contains the rendered copies of the repository's `docs/*.md`, `spec/`
contains the versioned Portable Agent Packages pages plus its public JSON
Schema.
`llms.txt` is an optional plain-text index for agents. Normal HTML and README
links also lead to `install.md`, so setup does not depend on automatic index
discovery. `build.mjs` copies every deployable file in `site/` into `site/build/`,
so it needs no build-script entry of its own.

`index.html` loads `home.css` and `feature-stories.css`; every other page loads
`styles.css` (the shared tokens, header, footer, and buttons, mirroring `home.css`) plus
`docs.css` (the reading layout). Both use system font stacks.

The company footer is authored in `index.html` and the documentation template
in `build.mjs`, with matching styles in `home.css` and `styles.css`. Its local
`assets/img/sebastian-software.svg` is the transparent company logo used by the
[open-source site](https://github.com/sebastian-software/oss.sebastian-software.com/blob/main/app/assets/logo-software.svg).
`assets/img/sebastian-consulting.svg` is the transparent consulting logo from
the [brand assets](https://github.com/sebastian-software/sebastian-brand/blob/main/sebastian-consulting/logo-consulting-transparent.svg).

## Color and theme

Every color is a token on `:root` in `home.css` and `styles.css`; the rules,
`docs.css`, `feature-stories.css`, and the inline accents in `index.html` use
tokens only. The site follows the OS color scheme. Each of the two base
stylesheets writes its dark palette twice: under
`@media (prefers-color-scheme: dark)` for `:root:not([data-theme="light"])`,
and under `:root[data-theme="dark"]` for screenshots and a later toggle.
`data-theme="light"` pins the light palette. Keep the two copies identical;
`tests/docs.sh` compares them.

The Dalo logo is a `<picture>` that switches to `assets/img/logo-dark.svg`
under `prefers-color-scheme: dark`, like the README; it follows the OS only, so
`data-theme` leaves it alone. In the dark palette the single-color wordmark is
lightened with a CSS filter, and the company logos keep their own colors on a
light plate. The film poster and the persona
avatars are images and look the same in both schemes.

## Build

```sh
(cd site && corepack pnpm install --frozen-lockfile)    # once, installs the Markdown renderer
node site/build.mjs        # render docs/, stamp the version, write site/build/
node site/build.mjs --check   # fail if the checked-in output is stale
```

`build.mjs` does four things:

1. renders `docs/*.md` and the published `docs/spec/*.md` sources into
   `site/docs/*.html` and `site/spec/0.1/*.html` with the site's own styles,
2. stamps the version from `Cargo.toml` into the version slots of
   `index.html` (`<span data-dalo-version>` and the JSON-LD `softwareVersion`),
   which release-please also keeps current through its `extra-files` entry,
3. regenerates `sitemap.xml`; its documentation entries come from `PAGES`, and
   every `<lastmod>` holds the `__DALO_LASTMOD__` placeholder,
4. assembles `site/build/`, the deployable tree, where each sitemap `<lastmod>`
   is the date of the last commit that touched the served file. Without full Git
   history (a shallow clone), every entry falls back to the build date.

The rendered documentation, the stamped version, and the sitemap template are
committed, so the site stays deployable from a plain checkout and `--check` can
prove they are current.

## Team workflow animation

The homepage uses `team-story.js` and native Web Animations to show three steps:
choose the team's skills in Git, connect the repository, and sync the same set
into each team member's agent. It plays once on entering view, offers pause and
replay controls, and pauses offscreen or while the document is hidden. Reduced
motion and JavaScript-free visits show the complete static result.

The original Dalo logo stays unchanged. The three fictional persona avatars are
self-hosted in `assets/img/personas/`; that directory's README records their
generation prompts and export dimensions.

The three feature illustrations use `feature-stories.js` and
`feature-stories.css`. Their timelines are independent: the pin and catalog
approval examples wait for an explicit example action before updating or
delivering a skill. The ownership example updates only its managed skill rows;
the personal folder is outside every animation and packet path. All examples
have static fallbacks, pause offscreen or in hidden documents, and can be
replayed. Reduced motion keeps the update and approval controls functional
without spatial animation. These controls only change the illustration.

## Binary assets

The terminal demo is retained for historical links and is no longer embedded
on the homepage. [Issue 960](https://github.com/sebastian-software/dalo/issues/960)
contains the original motion brief; the homepage now focuses its animation on
the shared team repository workflow described above.

Both binary assets are generated from checked-in Remotion sources in `video/`,
so neither is ever edited by hand:

```sh
pnpm --dir video install
pnpm --dir video run render      # site/assets/dalo-quickstart.mp4
pnpm --dir video run render:og   # site/assets/img/og.png
```

`render:og` renders the `DaloOg` still (`video/src/OgImage.tsx`) at 1200x630
in the light site design: the palette of `home.css`, the repository `logo.svg`,
and `site/assets/img/wordmark.svg`, shared with the video through
`video/src/brand.tsx`. The wordmark is "DALO" set in Outfit ExtraBold (SIL
Open Font License) and converted to outlines, so no page or render needs the
font itself. The pages use the system font stacks, which a rendered
image cannot, so both renders embed the self-hosted Hanken Grotesk and Geist
Mono from `site/assets/fonts` instead. The landing page, every rendered
`docs/*.html`, and the `spec/` pages all reference that one image, so a refresh
covers the whole site. `tests/docs.sh` checks the PNG header against the
declared `og:image:width` and `og:image:height`.

Uploading the image as the repository's GitHub social preview is a separate,
manual step in the repository settings.
The current specification is published at `/spec/0.1/`; `/spec/` is its static
landing page. The versioned schema is downloadable at
`/spec/0.1/plugin-v1.schema.json`.
`site/build/` is generated and ignored.

Run the build after changing `docs/*.md`, `index.html`, or the version.

## Redeploy checklist

Before redeploying `dalo.sh`, verify the static site against the shipped repo state:

- `node site/build.mjs --check` passes.
- Target paths match `src/target.rs` and the README target table.
- Terminal transcripts match the current CLI output.
- The stability section links only checkable facts; shipped features belong in
  feature content.
- Footer links resolve on `main`, including `README.md`, docs, issues,
  `LICENSE-MIT`, and `LICENSE-APACHE`.
- `install.sh` and `install.md` resolve from `https://dalo.sh/` and match README install guidance.
- `llms.txt` is in `site/build/`, every link in it resolves, and the landing page
  still advertises it through `<link rel="alternate" type="text/plain">`.
- `pnpm run render` in `video/` has refreshed `site/assets/dalo-quickstart.mp4` after video source changes.
- `pnpm run render:og` in `video/` has refreshed `site/assets/img/og.png` after tagline or brand changes.
- Runtime assets are self-hosted; the homepage makes no CDN/player request.
- `site/sitemap.xml` lists every published page (`build.mjs` generates it).

Quick checks:

```sh
rg -n "v[0-9]+\\.[0-9]+\\.[0-9]+|~/.agents/skills|dalo team init|dalo.toml|instruction" site/index.html
rg -n "version = " Cargo.toml
rg -n "Codex|OpenClaw" README.md src/target.rs site/index.html
sh -n site/install.sh
sh tests/docs.sh
```
