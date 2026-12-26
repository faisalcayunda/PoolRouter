---
name: PoolRouter
description: One visual system for the PoolRouter admin UI and the downstream API docs site, in BGN navy and SIPGN interaction blue.
colors:
  brand-navy: "#071e49"
  accent: "#0968f6"
  accent-hover: "#085cd8"
  accent-pressed: "#074eb8"
  accent-container: "#e7efff"
  on-accent: "#ffffff"
  ink: "#101928"
  ink-muted: "#475367"
  placeholder: "#667085"
  outline: "#7e8899"
  outline-variant: "#e4e7ec"
  surface: "#ffffff"
  surface-container-low: "#f5f7fb"
  surface-container: "#f0f2f5"
  surface-container-high: "#e4e7ec"
  scrim: "#101928"
  success: "#04802e"
  success-container: "#e7f6ec"
  on-success-container: "#036b26"
  warning: "#8a5a00"
  warning-container: "#f5b546"
  on-warning-container: "#101928"
  error: "#cb1a14"
  error-container: "#fbeae9"
  on-error-container: "#9e0a05"
  info: "#0968f6"
  info-container: "#e7efff"
  on-info-container: "#071e49"
  dark-background: "#0b1220"
  dark-surface: "#121b2e"
  dark-surface-raised: "#16233d"
  dark-border: "#2a3753"
  dark-ink: "#e6ebf5"
  dark-ink-muted: "#a3aec2"
  dark-ink-subtle: "#8592a8"
  dark-accent: "#3a86f8"
  dark-accent-on-raised: "#7fb0fb"
  dark-on-accent: "#0b1220"
  dark-success: "#6fcf8f"
  dark-success-container: "#0f2a1c"
  dark-warning: "#f0b45a"
  dark-warning-container: "#2e2210"
  dark-error: "#ff8a80"
  dark-error-container: "#3a1514"
  dark-info: "#7fb0fb"
  dark-info-container: "#0f2347"
typography:
  headline-large:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "25px"
    fontWeight: 600
    lineHeight: "32px"
  headline-small:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "20px"
    fontWeight: 700
    lineHeight: "28px"
  title-medium:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "18px"
    fontWeight: 700
    lineHeight: "24px"
  title-small:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 600
    lineHeight: "20px"
  body-large:
    fontFamily: "Inter Variable, system-ui, sans-serif"
    fontSize: "16px"
    fontWeight: 400
    lineHeight: "23px"
  body-medium:
    fontFamily: "Inter Variable, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: "20px"
  body-small:
    fontFamily: "Inter Variable, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: "16px"
  label-large:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 600
    lineHeight: "20px"
  label-small:
    fontFamily: "Inter Variable, system-ui, sans-serif"
    fontSize: "11px"
    fontWeight: 600
    lineHeight: "16px"
  docs-h1:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "2.5rem"
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: "-0.02em"
  docs-h2:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "1.75rem"
    fontWeight: 600
    lineHeight: 1.3
    letterSpacing: "-0.01em"
  docs-h3:
    fontFamily: "Hanken Grotesk Variable, system-ui, sans-serif"
    fontSize: "1.5rem"
    fontWeight: 600
    lineHeight: 1.35
    letterSpacing: "-0.01em"
  docs-body:
    fontFamily: "Inter Variable, system-ui, sans-serif"
    fontSize: "0.9375rem"
    fontWeight: 400
    lineHeight: 1.7
  code:
    fontFamily: "JetBrains Mono, ui-monospace, monospace"
    fontSize: "0.875em"
    fontWeight: 400
    lineHeight: 1.6
rounded:
  none: "0px"
  sm: "6px"
  md: "8px"
  lg: "12px"
  full: "9999px"
spacing:
  "1": "4px"
  "2": "8px"
  "3": "12px"
  "4": "16px"
  "6": "24px"
  "8": "32px"
  "12": "48px"
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    typography: "{typography.label-large}"
    rounded: "{rounded.md}"
    padding: "0 16px"
    height: "36px"
  button-primary-hover:
    backgroundColor: "{colors.accent-hover}"
    textColor: "{colors.on-accent}"
  button-primary-pressed:
    backgroundColor: "{colors.accent-pressed}"
    textColor: "{colors.on-accent}"
  button-secondary:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.brand-navy}"
    typography: "{typography.label-large}"
    rounded: "{rounded.md}"
    padding: "0 16px"
    height: "36px"
  button-destructive:
    backgroundColor: "{colors.error}"
    textColor: "{colors.on-accent}"
    typography: "{typography.label-large}"
    rounded: "{rounded.md}"
    padding: "0 16px"
    height: "36px"
  text-field:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    typography: "{typography.body-medium}"
    rounded: "{rounded.sm}"
    padding: "8px 12px"
    height: "40px"
  status-label-success:
    backgroundColor: "{colors.success-container}"
    textColor: "{colors.on-success-container}"
    typography: "{typography.label-small}"
    rounded: "{rounded.full}"
    padding: "2px 8px"
  status-label-error:
    backgroundColor: "{colors.error-container}"
    textColor: "{colors.on-error-container}"
    typography: "{typography.label-small}"
    rounded: "{rounded.full}"
    padding: "2px 8px"
  nav-item-active:
    backgroundColor: "{colors.accent-container}"
    textColor: "{colors.brand-navy}"
    typography: "{typography.label-large}"
    rounded: "{rounded.md}"
    padding: "8px 12px"
  table-header:
    backgroundColor: "{colors.surface-container-low}"
    textColor: "{colors.brand-navy}"
    typography: "{typography.label-large}"
    padding: "6px 16px"
  card:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "16px"
  dialog:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "24px"
  code-block:
    backgroundColor: "{colors.surface-container-low}"
    textColor: "{colors.ink}"
    typography: "{typography.code}"
    rounded: "{rounded.md}"
    padding: "12px 16px"
  code-inline:
    backgroundColor: "{colors.accent-container}"
    textColor: "{colors.brand-navy}"
    typography: "{typography.code}"
    rounded: "{rounded.sm}"
    padding: "1px 4px"
---

# Design System: PoolRouter

Status: Phase 2a target system, written 2026-11-16 from the shipped tokens (`frontend/src/styles/m3/*.css`, `docs-site/src/css/custom.css`), the Phase 1 audit (`/private/tmp/design-audit/`) and the owner's binding decisions. Values not shipped today are the target the next phase implements. Anything not derived from the shipped CSS, the audit or an owner decision is marked **PROPOSAL**. Every contrast ratio below was computed with the WCAG 2.x relative-luminance formula.

## Overview

**Creative North Star: "The Guarded Ledger"**

PoolRouter is the single door BGN applications pass through to reach Dukcapil, so every surface reads like a ledger kept by a careful clerk: each request, quota count and failure is written down plainly, in one navy-and-blue hand, with nothing decorative between the reader and the fact. The one exception is the sign-in screen, which carries a quiet line drawing of the routing itself. The admin UI and the docs site are two books of the same ledger. They share colour, type, radius, focus and motion, and differ only in mode and density.

Surface modes:

- **Admin UI, mode Operate.** Roles `platform_admin`, `operator`, `auditor`, `client_owner`. Dense, scannable, keyboard-first. Tables and forms carry the screen. Almost no motion. WCAG 2.2 AA.
- **Docs landing, mode Persuade-lite.** One hero that says what PoolRouter does and where to start, then routes into guides. No marketing claims, no invented numbers (PRODUCT.md: no customers or benchmarks exist).
- **Docs guides and API reference, mode Read.** The docs.strapi.io layout and function stay as they are (sidebar, 720 px article, TOC, API Explorer). Only colour, type and shared tokens converge with the admin UI.

The look is a serious internal government tool, neutral and restrained (PRODUCT.md, Positioning). Brand navy carries identity, the interaction blue marks only what can be clicked or is focused, and status colours appear only where a state exists.

**Key Characteristics:**
- Two colours of intent: navy for identity and headings, blue for interaction. Nothing else is "brand".
- Flat surfaces separated by 1 px lines and tonal steps; shadows only on layers that float.
- One heading face (Hanken Grotesk), one body face (Inter), one mono (JetBrains Mono) on both surfaces.
- One radius scale (6 / 8 / 12 / full) and one focus ring on both surfaces.
- Light theme only in the admin UI; the docs keep a dark theme re-derived from the same brand.
- A card, chart or figure exists only when real data backs it.

## Colors

A cool, low-chroma palette: deep government navy, one saturated interaction blue, grey-blue neutrals, and the shipped status hues.

### Primary
- **BGN Navy** (`brand-navy`): headings, wordmark, navigation text, table headers, active nav and tab labels, inline code text, the active lane and provider node of the sign-in motif. Source: BGN SIPGN `--BGN-Navy`. 16.27:1 on white, so it is safe at any size on any light surface.
- **SIPGN Interaction Blue** (`accent`): primary buttons, links, focus ring, selected checkbox, radio and switch, progress bars. Source: SIPGN `--ina-blue-500`. 4.86:1 on white, the narrowest AA pass in the system; treat it as text-capable only on white and `surface-container-low`.
- **Blue Hover / Pressed** (`accent-hover`, `accent-pressed`): button fill on hover (5.94:1 with white) and on press (7.52:1). Hover is gated by `(hover: hover) and (pointer: fine)`.
- **Pale Blue** (`accent-container`): selected table row, active nav item, active tab, inline code, info callout. Text on it is always navy (14.09:1), never blue (4.21:1, fails).

### Neutral
- **Ink** (`ink`): body text and data in the admin UI (17.62:1 on white).
- **Slate** (`ink-muted`): secondary text, helper text, docs prose paragraphs (7.77:1 on white, 7.25:1 on `surface-container-low`).
- **Placeholder Grey** (`placeholder`): input placeholders and the docs "Cari" field (4.97:1 on white, 4.64:1 on `surface-container-low`). **PROPOSAL** (new token; fixes the 1.8:1 "Cari" placeholder from the audit).
- **Control Outline** (`outline`): borders of inputs, checkboxes, outlined buttons (3.58:1 on white, 3.34:1 on `surface-container-low`; meets 1.4.11 at 3:1).
- **Hairline** (`outline-variant`): dividers and table row lines only (1.24:1, decorative, never the only boundary of a control).
- **Paper** (`surface`), **Mist** (`surface-container-low`), **Fog** (`surface-container`), **Cloud** (`surface-container-high`): page, page canvas and code background, hover fills, pressed fills. `surface-container-low` changes from the shipped `#f9fafb` to `#f5f7fb` (the owner's measured pairing); **PROPOSAL** for the value change.

### Status
Shipped admin values, kept. Status is never colour alone: it always carries a text label and an icon.
- **Success** (`success`, container `success-container`, text `on-success-container`): 5.08:1 white-on-fill; 5.99:1 text on container.
- **Warning** (`warning`, container `warning-container`, text `on-warning-container`): `warning` 5.93:1 on white; ink on the amber container 9.72:1.
- **Error** (`error`, container `error-container`, text `on-error-container`): 5.68:1 on white and white-on-fill; 7.22:1 text on container; 5.30:1 on `surface-container-low`.
- **Info** (`info` = `accent`, `info-container` = `accent-container`, `on-info-container` = navy): replaces the shipped `#0d5eba` so the system has one blue. 14.09:1 text on container.

### Docs dark theme
The docs site keeps its dark theme, re-derived from the brand. **PROPOSAL** for every value except `dark-accent` (owner: accent mixed 20% with white).
- **Night** (`dark-background`), **Night Surface** (`dark-surface`, sidebar, code, cards), **Night Raised** (`dark-surface-raised`, active nav, API Explorer panel), **Night Line** (`dark-border`, decorative 1.58:1; never the only control boundary).
- **Night Ink** (`dark-ink`) 15.66:1 on background, 14.38:1 on surface, 13.09:1 on raised.
- **Night Slate** (`dark-ink-muted`) 8.37 / 7.69 / 7.00:1. **Night Subtle** (`dark-ink-subtle`) 5.95:1 on background, 5.46:1 on surface: control borders, placeholders.
- **Night Blue** (`dark-accent`) links and focus: 5.30:1 on background, 4.87:1 on surface, **4.43:1 on raised (fails small text)**, so links on raised panels use `dark-accent-on-raised` (7.08:1). Filled buttons use `dark-on-accent` text (5.30:1); white on `dark-accent` is 3.53:1 and is forbidden for text.
- Status: `dark-success` 9.81:1, `dark-warning` 10.15:1, `dark-error` 8.20:1, `dark-info` 8.47:1 on background; on their own containers 8.04 / 8.42 / 7.09 / 7.03:1; `dark-ink` on every status container is 12.84:1 or more.
- In dark, navy is not a text colour (it is near the background). Headings use `dark-ink`.

### Contrast table and rules

| Pair | Ratio | Use | Never use |
|---|---|---|---|
| navy on white | 16.27 | any text | |
| navy on `accent-container` | 14.09 | text on selected and active states | |
| navy on `surface-container-low` | 15.17 | table header, code function names | |
| accent on white | 4.86 | links, text buttons, focus ring | |
| white on accent | 4.86 | primary button label | |
| accent on `surface-container-low` | 4.53 | links in code and table areas (barely passes) | on `surface-container` (4.33, fails) |
| accent on `accent-container` | 4.21 | ring and icons only (non-text 3:1) | any text |
| accent on navy | 3.35 | focus ring and 18.66 px bold or 24 px text on navy | body or label text |
| white on accent-hover / pressed | 5.94 / 7.52 | button states | |
| `#5f9df9`, `#90bbfb` (light blue scale) on white | 2.74 / 1.97 | decoration only (chart fills next to a label) | text, icons, borders of controls |
| ink-muted on white | 7.77 | secondary text | |
| placeholder on white | 4.97 | placeholders | |
| outline on white | 3.58 | control borders | text |
| hairline on white | 1.24 | dividers | control boundaries |
| dark-accent on dark-background | 5.30 | dark links, focus | |
| dark-accent on dark-surface-raised | 4.43 | ring and icons only | text (use `dark-accent-on-raised`, 7.08) |
| white on dark-accent | 3.53 | | any text (use `dark-on-accent`, 5.30) |

**The Navy on Pale Rule.** Text on `accent-container` is navy, never blue. Blue on pale blue is 4.21:1 and fails body text.

**The Blue Means Clickable Rule.** `accent` appears only on things that respond to input or show focus or selection. A heading, a stat, an icon tile or a decorative bar is never blue.

**The Light End Is Decoration Rule.** Tints of the accent lighter than `accent` (`#3a86f8` and up) never carry text or control boundaries on white.

### Docs code tokens
Fixes the audit's 2.56 to 4.29:1 code-token contrast. **PROPOSAL** (a Prism theme built from the palette). Light on `surface-container-low`: comment `#5b6577` 5.48, keyword `#0753c4` 6.43, string `#04702a` 5.83, number `#9a4600` 6.02, function navy 15.17, punctuation `ink-muted` 7.25, deleted/tag `#b0161b` 6.58, attribute `#7a2fb8` 6.69. Dark on `dark-surface`: comment `#98a4b9` 6.83, keyword `#7fb0fb` 7.78, string `#7ed69a` 9.80, number `#f2b46b` 9.42, plain `dark-ink` 14.38, deleted `#ff9a92` 8.42, attribute `#c6a0f6` 7.99. Every token clears 4.5:1; comments are not dimmed below that.

## Typography

**Heading Font:** Hanken Grotesk Variable (with system-ui, sans-serif)
**Body Font:** Inter Variable (with system-ui, sans-serif)
**Mono Font:** JetBrains Mono (with ui-monospace, monospace)

**Decision: one heading face, Hanken Grotesk.** Both candidates are self-hosted from npm through fontsource under SIL OFL 1.1 (`@fontsource-variable/hanken-grotesk` 5.3.0 in `frontend`, `@fontsource/poppins` 5.3.0 latin-600 only in `docs-site`; `frontend/src/assets/fonts` holds only an OFL.txt). Hanken Grotesk wins because it is a variable font (one file serves 600 and 700, which the admin typescale already uses), it is a neutral grotesk that fits "serious internal government tool, neutral and restrained", and the admin typescale is already built on it. Poppins is a friendly geometric face whose only reason in the docs was to echo the Strapi brand, and PRODUCT.md asks for Strapi's layout and patterns, not its brand. The docs site swaps `@fontsource/poppins` for `@fontsource-variable/hanken-grotesk`.

**Character:** a quiet grotesk for structure over a highly legible UI sans for data and prose; JetBrains Mono for every identifier, `code`, path, header and payload.

### Hierarchy, admin UI (Operate)
Shipped typescale, unchanged except where noted.
- **Headline large** (600, 25 px / 32 px): page title, one per screen.
- **Headline small** (700, 20 px / 28 px): section titles inside a page.
- **Title medium** (700, 18 px / 24 px) and **title small** (600, 14 px / 20 px): card and dialog titles, table group titles.
- **Body medium** (400, 14 px / 20 px): table cells, form values, default UI text. **Body large** (16 px / 23 px) for dialog body copy. **Body small** (12 px / 16 px): helper text, timestamps.
- **Label large** (600, 14 px / 20 px): buttons, tabs, table headers, nav items. **Label small** (600, 11 px / 16 px): status labels only.
- The shipped `headline-medium` (Inter 700, 28 px) is larger than `headline-large` and uses the body face. **PROPOSAL:** retire it and use `headline-large` instead.

### Hierarchy, docs (Read)
Shipped docs sizes, face changed to Hanken Grotesk.
- **H1** (600, 2.5 rem, line-height 1.15), **H2** (600, 1.75 rem, 1.3, margin-top 2.5 rem), **H3** (600, 1.5 rem, 1.35). Heading colour navy (dark: `dark-ink`).
- Tracking: the shipped Poppins values (-0.03em / -0.02em) are too tight for Hanken; **PROPOSAL:** -0.02em on H1 and -0.01em on H2 and H3.
- **Body** (400, 0.9375 rem, line-height 1.7) in `ink-muted`, measure capped by the 720 px article.
- **Code** at 0.875em of the surrounding text, JetBrains Mono 400 (700 is shipped for bold tokens).

**The One Face per Role Rule.** Headings are Hanken Grotesk, text and data are Inter, anything a developer would copy is JetBrains Mono, on both surfaces. No fourth face.

**The Identifier Is Mono Rule.** `code` values, endpoint paths, header names, client IDs and request IDs render in mono in tables, logs and prose alike.

## Layout

**Spacing scale:** 4 px base: 4, 8, 12, 16, 24, 32, 48 (`spacing` tokens). Admin component internals use 4 to 16; page sections use 24 and 32; docs sections 32 and 48.

**Admin UI (Operate density).** Navigation drawer on the left, content to the right. Breakpoints are the shipped M3 window classes: medium 600 px, expanded 840 px, large 1200 px, xlarge 1600 px. Desktop control heights stay as shipped: button 36 px, text field 40 px, icon button 32 / 40 / 48 px, table cell padding 6 px 16 px. Tables stay tables at every width; under 600 px they scroll horizontally inside their own container with the first column sticky, never the page.

**The first screen shows the job.** Each admin screen opens on its primary table or form. Summary cards appear above it only when an API returns their numbers (see States).

**Docs (Read).** Docusaurus layout as shipped: 280 px sidebar (52 px collapsed), article column, 252 px TOC, navbar 3.5 rem, Docusaurus breakpoint 997 px. The article content measure is **720 px** (owner decision; the shipped column is 760 px including 1.5 rem side padding).

**Touch targets.** Under `@media (pointer: coarse)`, every interactive element (button, icon button, text field, checkbox and radio hit area, tab, nav item, table row action, pagination control, docs sidebar link, TOC link, search) gets a minimum 44 × 44 px hit area, through `min-height` or a padded pseudo-element. Desktop density with a fine pointer does not change. This answers the audit: most targets at 390 px are under 44 px even though axe passes.

## Elevation & Depth

Flat by default. Depth comes from tonal steps (`surface` over `surface-container-low`) and 1 px hairlines. Shadows appear only on layers that float above the page: menus, selects, tooltips, date pickers, dialogs, side sheets, snackbars.

### Shadow Vocabulary
Shipped values, kept.
- **level1** (`0 1px 2px 0 rgba(16,24,40,0.05)`): optional resting edge for a card that sits on `surface-container-low`.
- **level2** (`0 4px 16px -4px` ink at 14%): menus, selects, tooltips, popovers.
- **level3** (`0 8px 24px -6px` ink at 16%): dialogs and side sheets.
- level4 and level5 are shipped but unused by this system; do not add new uses.

**The Floating Only Rule.** A shadow means "this layer covers the page and will go away". Resting cards and panels use a hairline, not a shadow. No coloured shadows, no glow.

## Shapes

**One radius scale for both surfaces:** `sm` 6 px, `md` 8 px, `lg` 12 px, `full` for pills. Reason: the docs already sit almost entirely on 8 px (17 of 35 declarations) and the admin uses 6 / 8 / 12 for 49 of its 55 class uses; the shipped 16 px and 20 px appear only on 5 large cards and 1 dialog, and softer corners read as consumer product, not a restrained government tool. Three steps cover every component.

- `sm` 6 px: text fields, selects, inline code, checkboxes, small badges that are not pills.
- `md` 8 px: buttons, nav items, code blocks, callouts, tooltips, menus, API Explorer inner fields.
- `lg` 12 px: cards, dialogs, side sheet inner panels, the API Explorer panel.
- `full`: status labels, chips, avatars, switches.

Borders are 1 px. Focus is drawn with `outline`, never by thickening the border.

## Components

### Buttons
Calm and decisive: one filled button per region, the rest quiet.
- **Shape:** `md` (8 px), height 36 px desktop, 44 px under coarse pointer, padding 0 16 px, label large.
- **Primary:** `accent` fill, white label (4.86:1). Hover `accent-hover`, pressed `accent-pressed`. One per form or dialog.
- **Secondary:** white fill, navy label, 1 px `outline` border. For cancel, back, export.
- **Text:** no fill, `accent` label; on `surface-container-low` it still passes (4.53:1), on `surface-container` it does not, so use secondary there.
- **Destructive:** `error` fill, white label (5.68:1). Its label names the act ("Cabut kredensial"), never "OK".
- **Disabled:** keep the shape, drop to `surface-container-high` fill with `ink-muted` label; add a reason in helper text when the cause is not obvious.
- Colour changes on hover and press are instant; the only allowed transition is `transform: scale(0.98)` on press, 120 ms ease-out, off under reduced motion. **PROPOSAL** (the press scale). The sign-in screens press deeper and slower (`auth-tekan`: `scale(0.97)`, 160 ms, same curve), on the SSO link too; keyboard presses never scale.

### Inputs / Fields
- **Style:** white fill, 1 px `outline` border, `sm` radius, 40 px height, padding 8 px 12 px, placeholder in `placeholder`. Label above the field, never placeholder-as-label.
- **Focus:** the system focus ring; the border also turns `accent`.
- **Error:** border `error`, message below in `error` with an icon, linked by `aria-describedby`. For API errors, show the problem+json `code` in mono next to the message.
- **Disabled / read-only:** `surface-container` fill, `ink-muted` text. Secrets are masked and never prefilled.

### Tables
The workhorse of Operate mode.
- Header row on `surface-container-low`, navy label-large text; rows white with 1 px hairline dividers; cell padding 6 px 16 px; numbers right-aligned with tabular figures.
- Row hover `surface-container` (hover-gated); selected row `accent-container` with navy text.
- **Endpoint disambiguation:** an endpoint cell shows the human `nama` first (body medium, ink) and the provider name second (body small, `ink-muted`). Two endpoints with the same path are never shown by path alone.
- Empty, loading and error states render inside the table body, not instead of the page.

### Status labels
- Pill (`full`), label small, container fill with its on-container text, plus a 12 px icon or dot. Text is always present ("Berhasil", "Gagal", "Kedaluwarsa"); colour is never the only signal.
- Mapping: success, warning, error, info, and neutral (`surface-container` with `ink-muted`) for "Nonaktif".

### Dialogs
- `lg` radius, white surface, level3 shadow, scrim `scrim` at 40% opacity (**PROPOSAL** for the opacity), padding 24 px, max width 560 px.
- Title says the action; body says exactly what will happen and what cannot be undone (PRODUCT.md principle 4); destructive confirm sits on the right with the destructive style.
- Enter: opacity 0 to 1 plus scale 0.97 to 1, 200 ms ease-out; exit 150 ms. Keyboard-opened dialogs from a shortcut appear without animation.

### Tabs
- Text tabs with label large. Active tab: navy label on `accent-container`, `md` radius pill-free (the shipped Tabs use `full`; **PROPOSAL** change to `md` so tabs and nav share one shape). Inactive: `ink-muted` label. No animated indicator sliding between tabs; tab switches are frequent.
- Docs code tabs use the same active treatment (replaces `#f0f0ff` / `#271fe0`).

### Navigation
- **Admin drawer:** white surface, hairline right edge, wordmark in navy. Items: label large, `ink-muted` icon and navy label; active item `accent-container` fill with navy label, weight 600. No side-tab bar on the active item.
- **Docs navbar and sidebar:** white navbar with hairline bottom, navy wordmark; sidebar links `ink-muted`, active link navy on `accent-container`. Sidebar and TOC collapse switch instantly (no width or flex-basis animation).
- **Brand surface (sign-in):** the sign-in, MFA code and forced password change screens share one frame (`features/auth/AuthShell.tsx`). The page is a `surface-container-low` canvas: brand mark and PoC label top left, one plain line saying what the console is (`ink-muted`, body small) top right from 840 px. The form sits on one white sheet in the middle (max 448 px, `lg` radius, hairline, padding 40 px, help line under a hairline at its foot); 48 px fields and primary action. From 840 px the sheet is flanked by a line drawing of the subject: on the left, several application nodes whose lanes converge into the sheet's left edge; on the right, one lane leaving the sheet to a single provider node. Lanes are `outline` at 45%, nodes are white with an `outline` edge; the one active lane and the provider are `brand-navy`. Never `accent` (nothing in it is clickable), never people, never numbers or app names. The drawing is inline SVG, `aria-hidden`, and its columns are `display:none` below 840 px. Below 600 px the sheet loses its frame and the page is plain `surface`.
  - **One way in.** `GET /auth/metode` decides the variant. `sso: false`: the username and password form only. `sso: true`: one primary action "Masuk" (an `<a>` to `/admin/v1/auth/oidc/mulai`) under a one-line explanation, no form and no divider. `/login?metode=password` is the unlinked break-glass form, honoured only when the password mode is `semua` or `platform_admin`.
  - **Motion.** The sheet enters once per page load (opacity 0 to 1, `translateY(8px) scale(0.99)` to rest, 240 ms, `cubic-bezier(0.23, 1, 0.32, 1)`); the MFA step and forced change mount without motion. Alerts on these screens fade in over 150 ms with no movement. Under reduced motion the entrance is a 160 ms fade and the press does not scale. The drawing is static.

### Code blocks
- `surface-container-low` fill (dark: `dark-surface`), 1 px hairline border, `md` radius, padding 12 px 16 px, JetBrains Mono, the code token palette above. Copy button top right, text button style, 44 px under coarse pointer.
- Inline code: `accent-container` fill, navy text (14.09:1), `sm` radius (replaces `#d9d8ff`).

### Callouts
- Docs admonitions and admin inline alerts share one form: status container fill, 1 px border in the same hue on all four sides, `md` radius, a 16 px icon, a bold title and body text in the on-container colour. No thick left stripe.

### API Explorer panel
- `lg` radius panel on `surface-container-low` (dark: `dark-surface-raised`), 1 px hairline, inner fields as text fields. Method badge is a mono label on a container (POST navy on `accent-container`, GET `on-success-container` on `success-container`, DELETE `on-error-container` on `error-container`). Send is the primary button. Response status uses status labels. Links inside the dark panel use `dark-accent-on-raised`.
- Until a sandbox URL exists (PRODUCT.md: undecided), the send action is disabled with a one-line reason. **PROPOSAL**.

### Cards
- White, `lg` radius, 1 px hairline, padding 16 px, no shadow at rest. Never nested inside another card. A card exists only if its content comes from a real data source.

## Do's and Don'ts

### Do:
- **Do** use `brand-navy` for headings, navigation and brand surfaces, and `accent` only for interaction, focus and selection.
- **Do** put navy, not blue, on `accent-container` (14.09:1 versus 4.21:1).
- **Do** draw one focus ring everywhere: `outline: 2px solid accent; outline-offset: 2px` (dark docs: `dark-accent`). Measured ring contrast: 4.86:1 on white, 4.53:1 on `surface-container-low`, 3.35:1 on navy, 4.21:1 on `accent-container`, 5.30:1 on `dark-background`, 4.43:1 on `dark-surface-raised`; all at or above the 3:1 non-text minimum. Thickness 2 px is a **PROPOSAL** (admin ships 3 px, docs 2 px).
- **Do** give every interactive element a 44 × 44 px hit area under `(pointer: coarse)` and leave fine-pointer density as shipped.
- **Do** show loading as a skeleton shaped like the data (table rows, field blocks), static under reduced motion; show empty as one sentence saying what is empty and why plus the next action the role may take; show errors with their `code` and a retry; confirm success inline for forms and with a snackbar for list actions.
- **Do** remove any card, KPI or chart that has no data source. The Log screen's four KPI cards are removed until the backend exposes an aggregate.
- **Do** show an endpoint's `nama` first and its provider name as secondary text.
- **Do** write Indonesian prose with English technical terms, in sentence case, with commas, colons or full stops instead of em or en dashes.
- **Do** animate only `transform` and `opacity`, with `cubic-bezier(0.23, 1, 0.32, 1)`, under 300 ms (tokens: fast 120 ms, base 200 ms, slow 280 ms, exit 150 ms), and set every duration to 0 under `prefers-reduced-motion: reduce`, including Checkbox, Radio and Switch.
- **Do** wrap every `:hover` rule in `@media (hover: hover) and (pointer: fine)` on both surfaces.
- **Do** keep docs code tokens at 4.5:1 or more in both themes.

### Don't:
- **Don't** show a placeholder card ("Menunggu API", "Segera hadir", dashes in place of numbers).
- **Don't** use the retired colours: admin lime `#a7c513` and its family (`#5a6b0a`, `#eff9be`, `#ebf8ab`, `#d0ee3c`), docs indigo `#4945ff` and its family (`#271fe0`, `#7b79ff`, `#d9d8ff`, `#f0f0ff`), the violet gradient end `#7c3aed`, or tertiary `#802f00`.
- **Don't** use gradient text, including the docs hero word (detector `gradient-text`); set it in solid navy.
- **Don't** use glows, halos or coloured shadows (`dark-glow`, `radial-halo`, `radial-spotlight-glow`).
- **Don't** mark an active or selected item with a thick coloured side stripe (`side-tab`, `border-accent-on-rounded`).
- **Don't** put a card inside a card (`nested-cards`).
- **Don't** use decorative blur or frosted glass; there is no `backdrop-filter` in this system.
- **Don't** put a grid-line background or a radial wash behind the docs hero (`codex-grid-background`, `radial-halo`); the hero sits on plain `surface`. **PROPOSAL** (both ship today on the docs landing).
- **Don't** set uppercase mono kickers or section labels with wide tracking above headings ("DOKUMENTASI API DOWNSTREAM", "MULAI CEPAT", "NAVIGASI"; detectors `kicker-above-heading`, `hero-eyebrow-chip`, `wide-tracking`). Use a sentence-case title-small label in `ink-muted`, or nothing. **PROPOSAL**.
- **Don't** colour section titles inside admin forms with the interaction or brand-accent colour (today they are lime-olive `#5a6b0a`); section titles are navy.
- **Don't** animate width, height, flex-basis, margin, colour or shadow; the docs sidebar and TOC collapse switch instantly.
- **Don't** animate frequent or keyboard-initiated actions: tab switches, row selection, menu opening from a shortcut, sort, filter, pagination.
- **Don't** use bounce or elastic easing (`bounce-easing`).
- **Don't** put `accent` text on `accent-container`, `surface-container`, or navy; don't put white text on `dark-accent`.
- **Don't** add a dark theme to the admin UI in this round (see Dark mode decision).
- **Don't** invent figures, customers or benchmarks on the docs landing.

## Dark mode decision

**Non-goal for the admin UI in this round.** Reason: no admin user has asked for it, the 29 v3 admin screens and their committed visual baselines would all need a second pass, and the risk sits on the same screens that carry NIK and quota. The tokens stay role-named (`surface`, `ink`, `accent`, `*-container`) so a later `[data-theme='dark']` block can map them to the docs dark set without touching components. The docs site keeps its dark theme, re-derived above.

## Migration map

| Current | Where | Replaced by |
|---|---|---|
| `--md-sys-color-primary` `#a7c513` (lime) | admin | `accent` `#0968f6` |
| `--md-sys-color-on-primary` `#101928` | admin | `on-accent` `#ffffff` |
| `--md-sys-color-primary-container` `#eff9be` | admin | `accent-container` `#e7efff` |
| `--md-sys-color-primary-text` `#5a6b0a` | admin | `brand-navy` (labels, selection) or `accent` (links) |
| `--md-sys-color-secondary` `#0d5eba` | admin | `accent` |
| `--md-sys-color-secondary-container` `#ebf8ab` | admin | `accent-container` |
| `--md-sys-color-info` `#0d5eba`, `info-container` `#ebeef5`, `on-info-container` `#052243` | admin | `info` = `accent`, `accent-container`, `brand-navy` |
| `--md-sys-color-accent` `#5a6b0a`, `accent-container` `#eff9be` | admin | `accent`, `accent-container` |
| `--md-sys-color-inverse-primary` `#d0ee3c` | admin | `#3a86f8` (`dark-accent`) |
| `--md-sys-color-tertiary*` | admin | removed |
| `--md-sys-color-surface-container-low` `#f9fafb` | admin | `#f5f7fb` (PROPOSAL) |
| `--ifm-color-primary` `#4945ff` and its 6 shades | docs light | `accent`; dark/darker/darkest `#085cd8` / `#074eb8` / `#053987`; light shades from the accent ramp |
| `--ifm-color-primary` `#7b79ff` and shades | docs dark | `dark-accent` `#3a86f8` |
| `--ifm-menu-color-active`, `--pr-tab-active-fg` `#4945ff` / `#271fe0` | docs | `brand-navy` on `accent-container` |
| `--pr-tab-active-bg` `#f0f0ff`, `--ifm-code-background` `#d9d8ff` | docs | `accent-container` |
| `--pr-grad-from` / `--pr-grad-to` | docs | removed; hero word solid navy |
| `--ifm-font-color-base` `#09090b`, `--ifm-color-content-secondary` `#52525b`, `--pr-muted` `#666687` | docs | `ink`, `ink-muted`, `ink-muted` |
| `--ifm-pre-background` `#f6f7f8`, `--pr-border-strong` `#dcdce4`, `--pr-border` | docs | `surface-container-low`, `outline` (controls) or `outline-variant` (dividers) |
| `--ifm-background-color` `#111113`, surface `#18181b`, `--pr-border-strong` `#4a4a6a` | docs dark | `dark-background`, `dark-surface`, `dark-border` / `dark-ink-subtle` |
| `--pr-adm-*` callout colours (light and dark) | docs | status container / on-container tokens |
| Poppins 600 (`--pr-font-heading`) | docs | Hanken Grotesk Variable 600 |
| Hanken Grotesk Variable | admin | unchanged |
| Focus 3 px `secondary` offset 2 px (admin), 2 px indigo (docs) | both | 2 px `accent`, offset 2 px |
| radius 4 px (docs) | docs | `sm` 6 px |
| radius 6 px `extra-small` | admin, docs | `sm` 6 px |
| radius 8 px `small`, `--ifm-global-radius`, 10 px | both | `md` 8 px |
| radius 12 px `medium` | both | `lg` 12 px |
| radius 16 px `large`, 20 px `extra-large` | admin, docs | `lg` 12 px |
| motion 300 ms `medium2`, 400 ms `medium4` | admin | `slow` 280 ms (400 ms retired) |
| easing `cubic-bezier(0.2, 0, 0, 1)` | admin | `cubic-bezier(0.23, 1, 0.32, 1)` |
