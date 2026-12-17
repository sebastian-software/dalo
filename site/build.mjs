#!/usr/bin/env node
// Builds the deployable dalo.sh tree.
//
//   node build.mjs           render docs/*.md into site/docs/, stamp the
//                            version into site/index.html, regenerate
//                            site/sitemap.xml, assemble site/build/
//   node build.mjs --check   verify the checked-in output is up to date
//
// The rendered documentation, the stamped version, and the sitemap template are
// committed so the site stays deployable from a plain checkout; --check keeps
// them honest. Only site/build/sitemap.xml carries real <lastmod> dates, read
// from Git history at deploy time.

import { execFileSync } from "node:child_process"
import { cp, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises"
import path from "node:path"
import { fileURLToPath } from "node:url"
import { renderMermaidSVG } from "beautiful-mermaid"
import { Marked } from "marked"

const siteDir = path.dirname(fileURLToPath(import.meta.url))
const rootDir = path.resolve(siteDir, "..")
const docsSourceDir = path.join(rootDir, "docs")
const buildDir = path.join(siteDir, "build")

const REPO = "https://github.com/sebastian-software/dalo"
const BLOB = `${REPO}/blob/main`
const SITE = "https://dalo.sh"
const SPEC_VERSION = "0.1"

// The documentation index groups pages by what a reader came to do, so a
// first-time visitor sees three short groups instead of every page at once.
const GROUPS = [
  {
    id: "start",
    title: "Start here",
    intro: "Start with the five-minute page, install and manage Dalo through your agent, or follow the command-line walkthrough.",
  },
  {
    id: "look-up",
    title: "Look things up",
    intro: "Commands, agents, packages, and the fix for every diagnostic.",
  },
  {
    id: "evaluate",
    title: "Evaluate and maintain",
    intro: "What Dalo promises, how it compares, and how to upgrade or remove it.",
  },
]

// Documentation pages published on dalo.sh, in reading order. The title comes
// from each document's own first heading; only navigation label, index group,
// summary, and sitemap hints (priority, changefreq) live here. The sitemap's
// documentation entries are generated from this list.
const PAGES = [
  {
    slug: "five-minutes",
    priority: "0.8",
    group: "start",
    label: "Five minutes",
    summary: "Install Dalo, link one agent, add one team source, and sync, in about five minutes.",
  },
  {
    slug: "assistant",
    priority: "0.8",
    group: "start",
    label: "Dalo assistant",
    summary: "Recommended: manage skills through your agent, backed by Dalo's approval, audit, and ownership checks.",
  },
  {
    slug: "getting-started",
    priority: "0.8",
    group: "start",
    label: "Getting started",
    summary: "The command-line walkthrough: pick your starting point, connect an agent, and sync skills.",
  },
  {
    slug: "projects",
    priority: "0.8",
    group: "start",
    label: "Project installations",
    summary: "Pin skills per repository so every clone restores the same set, and migrate a skills.sh project.",
  },
  {
    slug: "mcp",
    priority: "0.8",
    group: "start",
    label: "MCP servers",
    summary: "Select, approve, and sync a team MCP server, then connect it to your client.",
  },
  {
    slug: "team",
    priority: "0.8",
    group: "start",
    label: "Team repository",
    summary: "Publish a team source: pin external catalogs, advance a pin, and onboard a teammate.",
  },
  {
    slug: "reference",
    priority: "0.8",
    group: "look-up",
    label: "Command reference",
    summary: "Every command, flag, config file, JSON report, and diagnostic code.",
  },
  {
    slug: "agents",
    priority: "0.7",
    group: "look-up",
    label: "Agent integration",
    summary: "Supported agents, their skill directories, and how instruction packs are written.",
  },
  {
    slug: "plugins",
    priority: "0.7",
    group: "look-up",
    label: "Plugins",
    summary:
      "Portable plugin packages, their typed tools and hooks, and the separate approvals each one needs.",
  },
  {
    slug: "troubleshooting",
    priority: "0.7",
    group: "look-up",
    label: "Troubleshooting",
    summary: "Resolver, doctor, and security findings with the command that clears each one, plus the FAQ.",
  },
  {
    slug: "ci",
    priority: "0.7",
    group: "look-up",
    label: "Dalo in CI",
    summary: "Run a reproducible, non-interactive sync in a pipeline.",
  },
  {
    slug: "security",
    priority: "0.7",
    group: "evaluate",
    label: "Security overview",
    summary: "Trust boundaries, what the preflight blocks, the approval model, and the stated limits.",
  },
  {
    slug: "compatibility",
    priority: "0.8",
    group: "evaluate",
    label: "Compatibility",
    summary: "What is stable in 2.x, what is experimental, and how breaking changes are announced.",
  },
  {
    slug: "comparison",
    priority: "0.7",
    changefreq: "monthly",
    group: "evaluate",
    label: "Comparison",
    summary: "How Dalo compares with agentfiles and Vercel's skills CLI, and when each one is the better fit.",
  },
  {
    slug: "upgrading",
    priority: "0.8",
    group: "evaluate",
    label: "Upgrading",
    summary: "Upgrade a 1.x store to Dalo 2.0 with guided migration and backup, or move a 0.x store forward.",
  },
  {
    slug: "uninstall",
    priority: "0.6",
    group: "evaluate",
    label: "Uninstall",
    summary: "Remove targets, autosync, the store, and the binary.",
  },
]

const SPEC_PAGES = [
  {
    slug: "index",
    source: "README.md",
    label: "Specification",
    summary: "Portable Agent Packages draft 0.1: the passive package, tool, and hook contract.",
  },
  {
    slug: "compatibility",
    source: "compatibility.md",
    label: "Compatibility",
    summary: "Evidence-backed provider coverage and the limits of the draft 0.1 reference implementation.",
  },
]

const PUBLIC_SOURCE_ROUTES = new Map([
  ["docs/spec/README.md", `/spec/${SPEC_VERSION}/`],
  ["docs/spec/compatibility.md", `/spec/${SPEC_VERSION}/compatibility.html`],
  ["docs/spec/plugin-v1.schema.json", `/spec/${SPEC_VERSION}/plugin-v1.schema.json`],
])

// Files that belong to the build step itself and are never deployed.
const NOT_DEPLOYED = new Set(["build", "build.mjs", "node_modules", "package.json", "pnpm-lock.yaml", "README.md"])

const escapeHtml = (value) =>
  value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;")

// GitHub-compatible heading slugs, so anchors written against the Markdown
// sources keep working on the rendered pages.
const slug = (text) =>
  text
    .trim()
    .toLowerCase()
    .replace(/[^\w\- ]+/g, "")
    .replace(/\s+/g, "-")

const uniqueSlug = (text, seen) => {
  const base = slug(text)
  const count = seen.get(base) ?? 0
  seen.set(base, count + 1)
  return count === 0 ? base : `${base}-${count}`
}

// Links are written for the repository; rewrite them for the site. Resolve
// relative paths from the Markdown source first so nested docs retain their
// repository meaning (for example docs/spec/README.md -> docs/adr/...).
const rewriteLink = (href, sourcePath) => {
  if (/^(https?:|mailto:|#)/.test(href)) return href
  const [target, anchor = ""] = href.split("#")
  const suffix = anchor ? `#${anchor}` : ""
  if (target === "") return href

  const sourceDir = path.posix.dirname(sourcePath)
  const resolvedPath = path.posix.normalize(path.posix.join(sourceDir, target))
  const publishedRoute = PUBLIC_SOURCE_ROUTES.get(resolvedPath)
  if (publishedRoute) return `${publishedRoute}${suffix}`
  if (resolvedPath === "site/install.md") return `/install.md${suffix}`

  const docsMatch = resolvedPath.match(/^docs\/([^/]+)\.md$/)
  if (docsMatch && PAGES.some((page) => page.slug === docsMatch[1])) {
    return `/docs/${docsMatch[1]}.html${suffix}`
  }
  return `${BLOB}/${resolvedPath}${suffix}`
}

const renderMarkdown = (markdown, sourcePath) => {
  const seen = new Map()
  const toc = []
  let diagramCount = 0
  const marked = new Marked({ gfm: true })
  marked.use({
    renderer: {
      code(token) {
        if (token.lang !== "mermaid") return false

        const id = `doc-diagram-${++diagramCount}`
        const accessibility = {}
        // Mermaid reads these declarations natively on GitHub.
        const diagram = token.text.replace(/^[ \t]*acc(Title|Descr):[ \t]*(.+)$/gm, (_, key, value) => {
          accessibility[key] = value.trim()
          return ""
        })
        const { Title: title, Descr: description } = accessibility
        if (!title || !description) {
          throw new Error(`${sourcePath}: Mermaid diagram ${diagramCount} needs accTitle and accDescr`)
        }

        let svg
        try {
          svg = renderMermaidSVG(diagram, {
            bg: "var(--diagram-bg)",
            fg: "var(--ink)",
            line: "var(--diagram-line)",
            accent: "var(--rust)",
            surface: "var(--diagram-surface)",
            border: "var(--diagram-border)",
            transparent: true,
            font: "system-ui",
            padding: 16,
            nodeSpacing: 16,
            layerSpacing: 26,
          })
        } catch (error) {
          throw new Error(`${sourcePath}: could not render Mermaid diagram “${title}”`, { cause: error })
        }

        const width = Number(svg.match(/^<svg[^>]*\bwidth="([\d.]+)"/)?.[1])
        const scroll = width > 512 ? ` tabindex="0" aria-label="${escapeHtml(title)}"` : ""
        const accessibleSvg = svg
          // Keep the site's system fonts and confine SVG styles to this diagram.
          .replace(/^\s*@import .*$/gm, "")
          .replace(/^  (svg|text|\.mono) \{/gm, (_, selector) =>
            `${selector === "svg" ? `#${id}` : `#${id} ${selector}`} {`)
          // The renderer reuses marker IDs, even when diagrams share a page.
          .replace(/<marker id="([^"]+)"/g, `<marker id="${id}-$1"`)
          .replace(/url\(#([^)]+)\)/g, `url(#${id}-$1)`)
          .replace(/^<svg([^>]*?)>/, (_, attributes) =>
            `<svg id="${id}" role="img" aria-labelledby="${id}-title" aria-describedby="${id}-desc"${attributes}>\n` +
            `<title id="${id}-title">${escapeHtml(title)}</title>\n` +
            `<desc id="${id}-desc">${escapeHtml(description)}</desc>`)
        return `<figure class="doc-diagram"${scroll}>\n${accessibleSvg}\n</figure>\n`
      },
      heading(token) {
        const content = this.parser.parseInline(token.tokens)
        // The slug comes from the raw heading text, so anchors written against
        // the Markdown sources resolve on the rendered page too.
        const id = uniqueSlug(token.text, seen)
        // Links inside a heading would nest in the table of contents.
        if (token.depth === 2) toc.push({ id, html: content.replace(/<\/?a\b[^>]*>/g, "") })
        const inner =
          token.depth === 1 ? content : `<a class="doc-anchor" href="#${id}">${content}</a>`
        return `<h${token.depth} id="${id}">${inner}</h${token.depth}>\n`
      },
      link(token) {
        const text = this.parser.parseInline(token.tokens)
        const target = rewriteLink(token.href, sourcePath)
        const titleAttr = token.title ? ` title="${escapeHtml(token.title)}"` : ""
        const external = /^https?:/.test(target) ? ' rel="noopener"' : ""
        return `<a href="${escapeHtml(target)}"${titleAttr}${external}>${text}</a>`
      },
    },
  })
  // Wide command tables scroll inside the page instead of stretching it.
  const html = marked
    .parse(markdown)
    .replaceAll("<table>", '<div class="doc-table"><table>')
    .replaceAll("</table>", "</table></div>")
  return { html, toc }
}

// The brand is the homepage's logo and wordmark files, so the header reads the
// same on every page of the site. The logo follows the OS color scheme through
// <picture>, like the README.
const BRAND_MARK = (height) =>
  `<picture><source srcset="/assets/img/logo-dark.svg" media="(prefers-color-scheme: dark)" /><img class="brand-mark" src="/assets/img/logo.svg" width="${Math.round((height * 274) / 240)}" height="${height}" alt="" /></picture>`
const BRAND_WORD = (height) =>
  `<img class="brand-word" src="/assets/img/wordmark.svg" width="${Math.round((height * 2873) / 735)}" height="${height}" alt="" />`

const CHEVRON =
  '<svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M6 3.5 10.5 8 6 12.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>'

// The overview entry heads each side navigation: the docs index for the
// documentation, the static landing page for the specification.
const OVERVIEW = {
  docs: { slug: "index", label: "Overview", href: "/docs/" },
  spec: { slug: "landing", label: "Overview", href: "/spec/" },
}

const navEntries = (section, pages, prefix) => [
  OVERVIEW[section],
  ...pages.map((page) => ({
    slug: page.slug,
    label: page.label,
    href: `${prefix}${page.slug === "index" ? "" : `${page.slug}.html`}`,
  })),
]

const NAV = (current, entries, indent) =>
  entries
    .map(
      (entry) =>
        `${indent}<a href="${entry.href}"${entry.slug === current ? ' aria-current="page"' : ""}>${entry.label}</a>`,
    )
    .join("\n")

const TOP_NAV = (section, indent) =>
  [
    ["/", "Product"],
    ["/docs/", "Docs"],
    ["/spec/", "Spec"],
    [REPO, "GitHub"],
  ]
    .map(([href, label]) => {
      const external = href.startsWith("http") ? ' rel="noopener"' : ""
      const current = href === `/${section}/` ? ' aria-current="true"' : ""
      return `${indent}<a href="${href}"${external}${current}>${label}</a>`
    })
    .join("\n")

// "On this page": the level-2 headings of a long document, shown beside it on
// wide screens.
const TOC = (toc) =>
  toc.length < 2
    ? ""
    : `
  <nav class="doc-toc" aria-label="On this page">
    <p class="doc-toc-h">On this page</p>
    <ul>
${toc.map((entry) => `      <li><a href="#${entry.id}">${entry.html}</a></li>`).join("\n")}
    </ul>
  </nav>`

const shell = ({
  slug: current,
  title,
  description,
  canonical,
  body,
  toc = [],
  section = "docs",
  navPages = PAGES,
  navPrefix = "/docs/",
}) => {
  const sectionName = section === "spec" ? "Specification" : "Documentation"
  const entries = navEntries(section, navPages, navPrefix)
  const currentLabel = entries.find((entry) => entry.slug === current)?.label ?? escapeHtml(title)
  const tocHtml = TOC(toc)
  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${escapeHtml(title)} · Dalo ${sectionName.toLowerCase()}</title>
  <meta name="description" content="${escapeHtml(description)}" />
  <link rel="canonical" href="${canonical}" />
  <meta name="theme-color" content="#ffffff" media="(prefers-color-scheme: light)" />
  <meta name="theme-color" content="#0a1330" media="(prefers-color-scheme: dark)" />
  <meta property="og:type" content="article" />
  <meta property="og:site_name" content="Dalo" />
  <meta property="og:url" content="${canonical}" />
  <meta property="og:title" content="${escapeHtml(title)} · Dalo ${sectionName.toLowerCase()}" />
  <meta property="og:description" content="${escapeHtml(description)}" />
  <meta property="og:image" content="${SITE}/assets/img/og.png" />
  <meta property="og:image:width" content="1200" />
  <meta property="og:image:height" content="630" />
  <meta name="twitter:card" content="summary_large_image" />
  <link rel="icon" href="/assets/img/favicon.svg" type="image/svg+xml" />
  <link rel="icon" href="/assets/img/favicon.ico" sizes="any" />
  <link rel="apple-touch-icon" href="/assets/img/apple-touch-icon.png" />
  <link rel="stylesheet" href="/styles.css" />
  <link rel="stylesheet" href="/docs.css" />
  <link rel="describedby" type="text/plain" href="/llms.txt" title="Dalo agent documentation" />
</head>
<body class="doc-page">
<a class="skip-link" href="#main">Skip to content</a>

<header class="site-header">
  <div class="wrap">
    <a class="brand" href="/" aria-label="Dalo home">
      ${BRAND_MARK(34)}
      ${BRAND_WORD(16)}
      <span class="brand-section">${section}</span>
    </a>
    <nav class="nav site-nav" aria-label="Primary">
${TOP_NAV(section, "      ")}
    </nav>
    <div class="header-cta">
      <a class="pill-btn" href="/docs/assistant.html">Use your agent
        ${CHEVRON}
      </a>
      <details class="mobile-menu">
        <summary aria-label="Open navigation">
          <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true" focusable="false"><path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" d="M2.5 4h11M2.5 8h11M2.5 12h11"/></svg>
          <span class="sr-only">Menu</span>
        </summary>
        <nav class="mobile-nav" aria-label="Mobile">
${TOP_NAV(section, "          ")}
        </nav>
      </details>
    </div>
  </div>
</header>

<main id="main" class="doc-shell wrap${tocHtml ? " has-toc" : ""}">
  <nav class="doc-nav" aria-label="${sectionName}">
    <p class="doc-nav-h">${sectionName}</p>
${NAV(current, entries, "    ")}
  </nav>
  <details class="doc-menu">
    <summary><span class="doc-menu-label">${sectionName}</span> <span class="doc-menu-current">${currentLabel}</span></summary>
    <nav class="doc-menu-nav" aria-label="${sectionName}">
${NAV(current, entries, "      ")}
    </nav>
  </details>
  <article class="doc-body">
${body}
  </article>${tocHtml}
</main>

<footer class="site-footer" id="footer">
  <div class="wrap">
    <div class="footer-top">
      <div class="footer-brand">
        <a class="brand" href="/" aria-label="Dalo home">
          ${BRAND_MARK(30)}
          ${BRAND_WORD(14)}
        </a>
        <p>Your team's agent stack, versioned like code. Built in Rust.</p>
      </div>
      <nav class="footer-cols" aria-label="Footer">
        <div class="footer-col">
          <p class="footer-h">Product</p>
          <a href="/#how">How it works</a>
          <a href="/#quickstart">Quickstart</a>
          <a href="/#compare">Compare</a>
          <a href="/#stability">Stability</a>
        </div>
        <div class="footer-col">
          <p class="footer-h">Docs</p>
          <a href="/docs/">All documentation</a>
          <a href="/docs/assistant.html">Use Dalo through your agent</a>
          <a href="/docs/getting-started.html">Getting started</a>
          <a href="/docs/reference.html">Reference</a>
          <a href="/docs/troubleshooting.html">Troubleshooting</a>
          <a href="/spec/">Spec</a>
          <a href="/docs/security.html">Security</a>
          <a href="/install.md">Install guide</a>
          <a href="${REPO}/releases" rel="noopener">Releases</a>
        </div>
        <div class="footer-col">
          <p class="footer-h">Project</p>
          <a href="${REPO}" rel="noopener">GitHub</a>
          <a href="${BLOB}/CHANGELOG.md" rel="noopener">Changelog</a>
          <a href="${REPO}/security/policy" rel="noopener">Security policy</a>
          <a href="${BLOB}/LICENSE-MIT" rel="noopener">MIT license</a>
          <a href="${BLOB}/LICENSE-APACHE" rel="noopener">Apache-2.0 license</a>
          <a href="${REPO}/issues" rel="noopener">Issues</a>
        </div>
      </nav>
    </div>
    <div class="footer-company">
      <div>
        <a class="company-brand" href="https://sebastian-software.com" rel="noopener">
          <img src="/assets/img/sebastian-software.svg" width="212" height="41" alt="Sebastian Software GmbH" loading="lazy" />
        </a>
        <p class="footer-workshop"><a href="https://oss.sebastian-software.com" rel="noopener">Open-source projects</a></p>
      </div>
      <div class="footer-consulting">
        <h2>
          <a class="company-brand" href="https://sebastian-consulting.com/en/" rel="noopener">
            <img src="/assets/img/sebastian-consulting.svg" width="212" height="40" alt="Sebastian Consulting" loading="lazy" />
          </a>
        </h2>
        <p>TypeScript, React, Rust, and agentic software development.</p>
        <a class="link-arrow" href="https://sebastian-consulting.com/en/" rel="noopener">Work with us
          <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M3 8h9.5M8.5 3.5 13 8l-4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </a>
      </div>
    </div>
    <div class="footer-base">
      <span>© 2026 <a href="https://sebastian-software.com" rel="noopener">Sebastian Software GmbH</a></span>
      <nav class="footer-legal" aria-label="Legal">
        <a href="https://sebastian-software.com/privacy-policy" rel="noopener">Privacy Protection</a>
        <a href="https://sebastian-software.com/imprint" rel="noopener">Imprint</a>
      </nav>
    </div>
  </div>
</footer>
</body>
</html>
`
}

const docPage = async (page) => {
  const sourcePath = `docs/${page.slug}.md`
  const markdown = await readFile(path.join(rootDir, sourcePath), "utf8")
  const title = markdown.match(/^#\s+(.+)$/m)?.[1]?.trim()
  if (!title) throw new Error(`docs/${page.slug}.md has no level-1 heading`)
  const { html, toc } = renderMarkdown(markdown, sourcePath)
  const body = html.trimEnd()
  const source = `${BLOB}/${sourcePath}`
  return shell({
    slug: page.slug,
    title,
    description: page.summary,
    canonical: `${SITE}/docs/${page.slug}.html`,
    toc,
    body: `${body}\n<p class="doc-source">Source: <a href="${source}" rel="noopener">${sourcePath}</a></p>`,
  })
}

const specPage = async (page) => {
  const sourcePath = `docs/spec/${page.source}`
  const markdown = await readFile(path.join(rootDir, sourcePath), "utf8")
  const title = markdown.match(/^#\s+(.+)$/m)?.[1]?.trim()
  if (!title) throw new Error(`${sourcePath} has no level-1 heading`)
  const { html, toc } = renderMarkdown(markdown, sourcePath)
  const body = html.trimEnd()
  const outputPath = page.slug === "index" ? `spec/${SPEC_VERSION}/` : `spec/${SPEC_VERSION}/${page.slug}.html`
  const source = `${BLOB}/${sourcePath}`
  return shell({
    slug: page.slug,
    title,
    description: page.summary,
    canonical: `${SITE}/${outputPath}`,
    toc,
    section: "spec",
    navPages: SPEC_PAGES,
    navPrefix: `/spec/${SPEC_VERSION}/`,
    body: `${body}\n<p class="doc-source">Source: <a href="${source}" rel="noopener">${sourcePath}</a> · <a href="/spec/${SPEC_VERSION}/plugin-v1.schema.json">Download JSON Schema</a></p>`,
  })
}

const specIndexPage = () =>
  shell({
    slug: "landing",
    title: "Portable Agent Packages",
    description: "The experimental Portable Agent Packages draft 0.1 for passive skills, tools, instructions, and hooks.",
    canonical: `${SITE}/spec/`,
    section: "spec",
    navPages: SPEC_PAGES,
    navPrefix: `/spec/${SPEC_VERSION}/`,
    body: `<p class="doc-kicker">Experimental · draft ${SPEC_VERSION}</p>
<h1>Portable Agent Packages</h1>
<p class="doc-lede">An experimental author-facing profile for grouping skills, standing instructions, local tools, and event handlers into a package that a consumer can validate and review.</p>
<ul class="doc-cards">
<li>
  <a class="doc-card" href="/spec/${SPEC_VERSION}/">
    <span class="doc-card-title">Draft ${SPEC_VERSION}</span>
    <span class="doc-card-summary">Read the versioned specification, contract fields, validation stages, and bounded hook mapping.</span>
  </a>
</li>
<li>
  <a class="doc-card" href="/spec/${SPEC_VERSION}/compatibility.html">
    <span class="doc-card-title">Compatibility</span>
    <span class="doc-card-summary">See provider evidence and the limits of the current reference fixtures.</span>
  </a>
</li>
<li>
  <a class="doc-card" href="/spec/${SPEC_VERSION}/plugin-v1.schema.json">
    <span class="doc-card-title">JSON Schema</span>
    <span class="doc-card-summary">Download <code>plugin-v1.schema.json</code> for editor assistance and structural validation.</span>
  </a>
</li>
</ul>`,
  })

const indexPage = () => {
  const card = (page) => `<li>
  <a class="doc-card" href="/docs/${page.slug}.html">
    <span class="doc-card-title">${page.label}</span>
    <span class="doc-card-summary">${escapeHtml(page.summary)}</span>
  </a>
</li>`
  const ungrouped = PAGES.filter((page) => !GROUPS.some((group) => group.id === page.group))
  if (ungrouped.length > 0) {
    throw new Error(`documentation pages without an index group: ${ungrouped.map((page) => page.slug).join(", ")}`)
  }
  const sections = GROUPS.map(
    (group) => `<h2 id="${group.id}">${group.title}</h2>
<p class="doc-group-intro">${escapeHtml(group.intro)}</p>
<ul class="doc-cards">
${PAGES.filter((page) => page.group === group.id)
  .map(card)
  .join("\n")}
</ul>`,
  ).join("\n")
  return shell({
    slug: "index",
    title: "Documentation",
    description:
      "Dalo documentation: starting points for a first sync, the command reference, troubleshooting, security, and compatibility.",
    canonical: `${SITE}/docs/`,
    body: `<p class="doc-kicker">Documentation</p>
<h1>Dalo documentation</h1>
<p class="doc-lede">Start with <a href="/docs/assistant.html">Dalo through your agent</a>,
the recommended way to install Dalo and manage your skills. Your agent handles
commands and reports while Dalo enforces its approval, audit, and ownership checks.
For commands, use the
<a href="/docs/getting-started.html">getting started walkthrough</a>.
The agent installation guide lives at <a href="/install.md">install.md</a>, the release history in the
<a href="${BLOB}/CHANGELOG.md" rel="noopener">changelog</a>.</p>
${sections}`,
  })
}

const readVersion = async () => {
  const manifest = await readFile(path.join(rootDir, "Cargo.toml"), "utf8")
  const version = manifest.match(/^version\s*=\s*"([^"]+)"/m)?.[1]
  if (!version) throw new Error("no version in Cargo.toml")
  return version
}

// Keep the checked-in landing page free of deploy-time placeholders: the
// version lives in real, annotated slots that release-please and this script
// both know how to update. The legacy `__DALO_VERSION__` token is still
// substituted so a page that has not been converted yet keeps working.
const VERSION_TOKEN = "__DALO_VERSION__"
const LASTMOD_TOKEN = "__DALO_LASTMOD__"

const stampVersion = (html, version) => {
  let replacements = 0
  const stamped = html
    .replace(/(<span data-dalo-version>)[^<]*(<\/span>)/g, (_match, open, close) => {
      replacements += 1
      return `${open}${version}${close}`
    })
    .replace(/("softwareVersion":\s*")[^"]*(")/g, (_match, open, close) => {
      replacements += 1
      return `${open}${version}${close}`
    })
    .replaceAll(VERSION_TOKEN, version)
  if (replacements < 3) throw new Error(`site/index.html lost its version slots (found ${replacements})`)
  return stamped
}

// Every public URL with the committed file it serves. The documentation entries
// come from PAGES, so a new page cannot be left out of the sitemap.
const SITEMAP = [
  { loc: "/", file: "index.html", changefreq: "weekly", priority: "1.0" },
  { loc: "/docs/", file: "docs/index.html", changefreq: "weekly", priority: "0.9" },
  ...PAGES.map((page) => ({
    loc: `/docs/${page.slug}.html`,
    file: `docs/${page.slug}.html`,
    changefreq: page.changefreq ?? "weekly",
    priority: page.priority,
  })),
  { loc: "/spec/", file: "spec/index.html", changefreq: "monthly", priority: "0.8" },
  { loc: `/spec/${SPEC_VERSION}/`, file: `spec/${SPEC_VERSION}/index.html`, changefreq: "monthly", priority: "0.8" },
  {
    loc: `/spec/${SPEC_VERSION}/compatibility.html`,
    file: `spec/${SPEC_VERSION}/compatibility.html`,
    changefreq: "monthly",
    priority: "0.7",
  },
  {
    loc: `/spec/${SPEC_VERSION}/plugin-v1.schema.json`,
    file: `spec/${SPEC_VERSION}/plugin-v1.schema.json`,
    changefreq: "monthly",
    priority: "0.6",
  },
  { loc: "/install.md", file: "install.md", changefreq: "weekly", priority: "0.6" },
  { loc: "/llms.txt", file: "llms.txt", changefreq: "monthly", priority: "0.5" },
  { loc: "/install.sh", file: "install.sh", changefreq: "weekly", priority: "0.6" },
]

const missingPriority = SITEMAP.filter((entry) => !entry.priority)
if (missingPriority.length > 0) {
  throw new Error(`sitemap entries without a priority: ${missingPriority.map((entry) => entry.loc).join(", ")}`)
}

// The committed sitemap keeps the __DALO_LASTMOD__ placeholder so --check never
// depends on Git history; the deploy build fills in each file's own date.
const renderSitemap = (lastmodFor) => `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${SITEMAP.map(
  (entry) => `  <url>
    <loc>${SITE}${entry.loc}</loc>
    <lastmod>${lastmodFor(entry)}</lastmod>
    <changefreq>${entry.changefreq}</changefreq>
    <priority>${entry.priority}</priority>
  </url>`,
).join("\n")}
</urlset>
`

const git = (...args) =>
  execFileSync("git", args, { cwd: rootDir, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim()

// The date of the last commit that touched each served file. A shallow clone
// reports its tip commit for every file, and a checkout without Git reports
// nothing, so both fall back to the build date rather than inventing history.
const gitLastmod = (fallback) => {
  let usable = false
  try {
    usable = git("rev-parse", "--is-shallow-repository") === "false"
  } catch {
    usable = false
  }
  if (!usable) {
    console.warn("sitemap: no full Git history; every <lastmod> uses the build date")
    return () => fallback
  }
  return (entry) => {
    try {
      return git("log", "-1", "--format=%cs", "--", path.posix.join("site", entry.file)) || fallback
    } catch {
      return fallback
    }
  }
}

const collect = async () => {
  const version = await readVersion()
  const lastmod = new Date().toISOString().slice(0, 10)
  const files = new Map()
  for (const page of PAGES) files.set(`docs/${page.slug}.html`, await docPage(page))
  files.set("docs/index.html", indexPage())
  for (const page of SPEC_PAGES) {
    const output = page.slug === "index" ? `spec/${SPEC_VERSION}/index.html` : `spec/${SPEC_VERSION}/${page.slug}.html`
    files.set(output, await specPage(page))
  }
  files.set("spec/index.html", specIndexPage())
  files.set(
    `spec/${SPEC_VERSION}/plugin-v1.schema.json`,
    await readFile(path.join(docsSourceDir, "spec/plugin-v1.schema.json"), "utf8"),
  )
  files.set("index.html", stampVersion(await readFile(path.join(siteDir, "index.html"), "utf8"), version))
  files.set("sitemap.xml", renderSitemap(() => LASTMOD_TOKEN))
  return { files, version, lastmod }
}

const main = async () => {
  const check = process.argv.includes("--check")
  const { files, version, lastmod } = await collect()

  // Tracked outputs: the rendered documentation, the stamped landing page, and
  // the sitemap template.
  const tracked = [...files.keys()]
  const drift = []
  for (const name of tracked) {
    const target = path.join(siteDir, name)
    const current = await readFile(target, "utf8").catch(() => null)
    if (current === files.get(name)) continue
    drift.push(name)
    if (!check) {
      await mkdir(path.dirname(target), { recursive: true })
      await writeFile(target, files.get(name))
    }
  }

  if (check) {
    if (drift.length > 0) {
      console.error(`stale site output: ${drift.join(", ")}`)
      console.error("run `node site/build.mjs` and commit the result")
      process.exitCode = 1
      return
    }
    console.log(`site output is current (dalo ${version})`)
    return
  }

  // site/build/ is the deployable tree: the checked-in site plus deploy-time
  // values that must not live in the repository.
  await rm(buildDir, { recursive: true, force: true })
  await mkdir(buildDir, { recursive: true })
  for (const entry of await readdir(siteDir, { withFileTypes: true })) {
    if (NOT_DEPLOYED.has(entry.name)) continue
    await cp(path.join(siteDir, entry.name), path.join(buildDir, entry.name), { recursive: true })
  }
  await writeFile(path.join(buildDir, "sitemap.xml"), renderSitemap(gitLastmod(lastmod)))

  const changed = drift.length > 0 ? `updated ${drift.join(", ")}; ` : ""
  console.log(`${changed}built site/build/ for dalo ${version} (built ${lastmod})`)
}

await main()
