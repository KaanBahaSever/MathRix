# 01 — Brand and Design System

> [!NOTE]
> **Status:** Locked (Stage 1). This document is the single source of truth for the MathRix brand, app icon, theme tokens, typography, and visual language. The GPUI implementation of these tokens is described in [02-ui-and-2d-editor.md](02-ui-and-2d-editor.md); the product context is in [00-overview.md](00-overview.md).
>
> Related decisions: [ADR-0009](../adr/ADR-0009.md) (non-reactive worksheet and clean UI) · [ADR-0008](../adr/ADR-0008.md) (domain, angle unit, and decimal display). Release sequencing: [ROADMAP.md](../ROADMAP.md).

---

## 1. Brand

| Item | Decision |
| :--- | :--- |
| Product name | **MathRix** (capital M, capital R) |
| CLI command | `mathrix` |
| Tagline | *Local, deterministic, GPU-accelerated mathematics — built for humans, ready for AI agents.* |
| Identity carrier | A mathematical object, not a letterform: the saddle surface `z = x² − y²`, whose silhouette reads as an **M** |
| Signature theme | **Defter** (Light) |
| Type system | Inter (UI) · STIX Two Math (math; New Computer Modern Math as an option) · JetBrains Mono (code, CLI, large numbers) |

### 1.1 Design principles

1. **The largest thing on screen is the mathematics, not the interface.**
2. **No commands to memorize.** The user types or taps a template; MathRix suggests what can be done next.
3. **Input is never erased.** An unsolved expression stays in the worksheet; each solution is attached beneath it as a linked card.
4. **One primary action.** Every input shows exactly one filled chip, at most three secondary chips, and one `More ⋯` chip.
5. **Warmth first, then power.** A high-school student should feel at ease on first launch; a rocket engineer should still find all the depth they need.

### 1.2 Red-line clean UX principles

These rules are non-negotiable. Any feature that would violate them must find another entry point (see [ADR-0009](../adr/ADR-0009.md)).

- **Fixed layout.** Top bar, left keypad, worksheet, right drawer, and the hybrid input at the bottom. This layout never changes, regardless of how many courses or features are added.
- **No course buttons on the main screen.** All 15+ courses (34 in the curriculum map, see [05-curriculum-map.md](05-curriculum-map.md)) are reached through exactly three doors: contextual chips, the `Ctrl+K` command palette, and a single **Courses** drawer.
- **No technical indicators by default.** Thread counts, MCP/IPC status, backend names, and hardware details appear only when relevant, as a small pill or inside an expandable panel.
- **No modal dialogs for mode warnings.** A one-line note under the card with a single fix-it chip (for example, "Switch to radians").
- **Result cards stay minimal.** Exact result, decimal approximation, and at most one verdict badge. Steps, certificates, and provenance are one click away, never shown by default.
- **Chips never trigger computation.** Chips are produced from the AST and type information alone.
- **Non-reactive worksheet.** Changing a definition marks dependent cells as stale and offers one-click **Update all**; nothing recomputes behind the user's back.

### 1.3 Design history

The first (v1) exploration produced thin-line, diagram-like icons that collapsed at 16 px, letter-based monograms, and four themes that were all variations of a dark developer IDE. The v2 round reset the direction: icons as single tactile objects with light, material, and a focal point; identity carried by a mathematical object instead of a letter; warm, bright themes with the light mode treated as first-class; and a screen centered on 2D math and smart chips instead of code. Three v2 concepts were explored (an ink integral on dotted paper, a frosted-glass matrix window, and a ceramic saddle surface). The user favored the warmth and "solution dot" of the first and the saddle form of the third; the saddle evolved into three M-saddle finalists, from which the **Porcelain M-Saddle** was locked, adopting the coral solution dot of the notebook-enamel finalist.

---

## 2. App Icon: Porcelain M-Saddle with Solution Dot *(locked)*

> [!IMPORTANT]
> All icon images produced during exploration are **AI-generated concept art** (JPEG/PNG). They are valuable as direction but are **not production assets**: the geometry is not exactly `z = x² − y²`, they cannot be reproduced, and they have no pixel alignment at small sizes. They are intentionally not embedded in the repository documentation and must never ship in a package.

### 2.1 Concept

- **Geometry.** The saddle surface `z = x² − y²` (a hyperbolic paraboloid), seen from a corner with a camera raised roughly **20°**. The two rising corners form the left and right **peaks**, the low rear corner forms the **valley** between them, and the steep outer flanks form the **legs** of the M. There is no letter in the silhouette; the M emerges from the surface itself.
- **Material and color.** A pastel lavender tile with a thick, white porcelain rim. The surface is painted with **five height bands**: violet → sky blue → mint → amber → coral (cool at the peaks, warm at the lowest point), so the surface is colored by its own level curves. This ties the icon directly to the MathRix 3D plotting engine.
- **Solution dot.** A small **coral sphere sits exactly at the saddle point** `(0, 0, 0)`: a nod to the critical point in mathematics and to the "solution dot" of the earlier ink-integral concept. It tells the user: *this is a surface, and this is its special point.*
- **Lighting and mask.** Key light from the top-left at 45°. macOS superellipse squircle mask with 4× anti-aliasing on transparent RGBA. Light tiles carry a 1 px `rgba(0,0,0,.08)` inner stroke. No text inside the icon.

**Known risks** (to be checked in every scale test):

- At 48 px, the white porcelain and the two "root-like" legs can read as a **tooth**.
- The form can drift from a saddle towards a **bowl**.

**Mitigations:** slim the legs, raise rim/edge contrast, and slightly enlarge the coral sphere; keep the saddle curvature mathematically exact (the master render guarantees this).

### 2.2 Production pipeline

| Asset | Production | Notes |
| :--- | :--- | :--- |
| **Master render, 1024 px** | Blender (or, later, MathRix's own 3D engine) using the **real `z = x² − y²` geometry**, porcelain material, 5 contour bands, coral solution sphere at the saddle point | A reproducible `.blend` file plus a parameter file are kept in the repository |
| **Squircle-masked app icon** | 1024 → macOS squircle (4× AA); a square + rounded-corner variant for Windows and Linux | Apply the 48 px "tooth" mitigations: slimmer legs, higher edge contrast, slightly larger sphere |
| **16 / 24 / 32 px vectors** | Hand-drawn, **pixel-aligned SVG**. Bands reduced to 2; the coral sphere is kept | Never obtained by downscaling the render |
| **Monochrome tray glyph** | A thick M-strip with an **open bottom edge**: the peak–valley–peak curve along the top, two outer legs descending, one level curve inside. 2 px stroke at 16 px. Black + alpha template | macOS template image. A closed bottom edge reads as a **crown** or an **open book** at small sizes and is not allowed |
| **`.mathrix` worksheet file icon** | Notebook-enamel variant: cream dotted-notebook tile, ink-blue → petrol → amber → coral enamel bands, coral solution sphere | Must be clearly distinguishable from the app icon |
| **Packages** | Windows `.ico` (16, 20, 24, 32, 40, 48, 64, 256); macOS `.icns` (16–1024, @1x/@2x); Linux hicolor PNG set + scalable SVG + `.desktop` entry | macOS 26 layered icon format (Icon Composer) to be evaluated separately |

---

## 3. Theme System (3 Themes × Light/Dark)

### 3.1 Shared semantics

- **Unsolved input** is rendered in the **ink** color (neutral `text`).
- **Chips** are tinted pills.
- **Results** use the accent colors. An **Exact** result is always large and carries the `=` badge; an **Approx** result is shown with `≈`, smaller and calmer.
- **Contrast.** Every text token reaches **≥ 4.5:1** against its own background. All 6 palettes passed the WCAG audit with a minimum of **4.73:1**. The check runs as a local `cargo test` (see [02-ui-and-2d-editor.md](02-ui-and-2d-editor.md) §5.2).

**Token dictionary**

| Token | Role |
| :--- | :--- |
| `bg` | Window background |
| `sidebar` | Keypad panel |
| `canvas` | Worksheet area (with optional grid color) |
| `card` | Input and solution cards |
| `inputWell` | Hybrid input field |
| `stepBg` | Step-by-step drawer |
| `border` | Hairlines and card borders |
| `text` / `muted` | Primary and secondary text |
| `primary` | Main accent (ink) |
| `secondary` | Second accent for graphics, icons, root markers, highlight stripes |
| `secondaryText` | Text-safe variant of `secondary` (see §3.5) |
| `exact` / `exactBadge` | Exact result text / badge background |
| `approx` | Decimal approximation text |
| `chipPrimary` | Filled primary chip (background / text) |
| `chip` | Secondary chip (background / border / text) |
| `chipDone` | Applied chip (background / text) |
| `slot` / `slotActive` | Empty 2D template slot / active slot outline |
| `plot1`–`plot6` | Plot series palette |

### 3.2 Theme 1: "Defter" (Notebook) — *signature default*

Ivory paper, fountain-pen ink, and coral, with the warmth of Typst and Craft. The worksheet shows a dot grid with **24 px** spacing.

| Token | Light · "Defter" | Dark · "Gece Defteri" (Night Notebook) |
| :--- | :--- | :--- |
| `bg` | `#EFEBE3` | `#141311` |
| `sidebar` | `#F6F3EC` | `#1A1916` |
| `canvas` (+ dot grid) | `#FBF9F4` (+`#E6E0D3`) | `#1F1E1A` (+`#2E2C27`) |
| `card` | `#FFFFFF` | `#26241F` |
| `inputWell` | `#FFFFFF` | `#1B1A17` |
| `stepBg` | `#F5F2EA` | `#2C2A24` |
| `border` | `#E2DCCF` | `#38352E` |
| `text` / `muted` | `#1D1B17` / `#6B655A` | `#EDE8DE` / `#A39C8E` |
| `primary` (ink) | `#2B4ACB` | `#8FA6FF` |
| `secondary` (coral) | `#E5553A` | `#FF8A6B` |
| `secondaryText` | `#B53A22` | `#FF8A6B` |
| `exact` / `exactBadge` | `#2340B8` / `#E9EDFF` | `#AFC0FF` / `#262D4D` |
| `approx` | `#3E7C76` | `#7CC4B8` |
| `chipPrimary` background / text | `#2B4ACB` / `#FFFFFF` | `#8FA6FF` / `#10152E` |
| `chip` background / border / text | `#FFFFFF` / `#D9D2C3` / `#2A2722` | `#2A2823` / `#45413A` / `#E6E0D4` |
| `chipDone` background / text | `#E6F2EE` / `#1F6B5C` | `#1E3330` / `#8FD9C8` |
| `slot` / `slotActive` | `#EEF1FF` / `#2B4ACB` | `#232A45` / `#8FA6FF` |
| `plot1`–`plot6` | `#2B4ACB` `#D55E00` `#009E73` `#CC79A7` `#E69F00` `#56B4E9` | `#8FA6FF` `#FF9A5C` `#3CCB9C` `#E89AC7` `#F2C14E` `#7FD0F5` |

### 3.3 Theme 2: "Gökyüzü" (Sky)

A 2026 reading of Microsoft Mathematics' airy blue: the clarity of Desmos and the cheer of sunflower yellow. White cards on a very faint blue grid.

| Token | Light · "Gökyüzü" | Dark · "Gece Gökyüzü" (Night Sky) |
| :--- | :--- | :--- |
| `bg` | `#EAF0F7` | `#0B1220` |
| `sidebar` | `#F3F7FC` | `#0F1829` |
| `canvas` (+ grid) | `#F7FAFD` (+`#E6EDF6`) | `#121C30` (+`#1B2840`) |
| `card` | `#FFFFFF` | `#172338` |
| `inputWell` | `#FFFFFF` | `#0F182A` |
| `stepBg` | `#F1F5FB` | `#1B2940` |
| `border` | `#D5DEEA` | `#26354F` |
| `text` / `muted` | `#0E1A2B` / `#5A6B82` | `#E6EEF9` / `#93A3BC` |
| `primary` (sky blue) | `#1663E0` | `#5EA2FF` |
| `secondary` (sunflower) | `#FFB21E` | `#FFC547` |
| `secondaryText` | `#945E00` | `#FFC547` |
| `exact` / `exactBadge` | `#0B4FC0` / `#E2ECFF` | `#93C2FF` / `#1A2E52` |
| `approx` | `#56657A` | `#A3B1C6` |
| `chipPrimary` background / text | `#1663E0` / `#FFFFFF` | `#5EA2FF` / `#06142B` |
| `chip` background / border / text | `#FFFFFF` / `#CBD7E6` / `#13253D` | `#1A2740` / `#2E4061` / `#DCE6F5` |
| `chipDone` background / text | `#E3F5EA` / `#1A7A45` | `#15342A` / `#7FDCA4` |
| `slot` / `slotActive` | `#EAF2FF` / `#1663E0` | `#1A2C4D` / `#5EA2FF` |
| `plot1`–`plot6` | `#1663E0` `#E8590C` `#2B9348` `#B5179E` `#F2A900` `#00A6C8` | `#5EA2FF` `#FF8C42` `#4CC38A` `#E879C9` `#FFD15C` `#3DD6E8` |

### 3.4 Theme 3: "Prizma" (Prism)

Lavender, mint, and coral: Linear-grade refinement with toy-like tactility. The most playful theme for younger students, yet still serious for researchers.

| Token | Light · "Prizma" | Dark · "Prizma Gece" (Prism Night) |
| :--- | :--- | :--- |
| `bg` | `#F1EEF8` | `#110F1A` |
| `sidebar` | `#F7F5FC` | `#161321` |
| `canvas` (+ grid) | `#FCFBFF` (+`#ECE7F7`) | `#1A1727` (+`#262139`) |
| `card` | `#FFFFFF` | `#211D31` |
| `inputWell` | `#FFFFFF` | `#171424` |
| `stepBg` | `#F4F1FB` | `#282339` |
| `border` | `#E0DAEE` | `#342E4A` |
| `text` / `muted` | `#1A1530` / `#6A6385` | `#EEEAF8` / `#A69FBF` |
| `primary` (violet) | `#6A45F5` | `#A58BFF` |
| `secondary` (mint) | `#10B48A` | `#4FD6AE` |
| `secondaryText` | `#0A755A` | `#4FD6AE` |
| `exact` / `exactBadge` | `#5232DE` / `#EEE8FF` | `#BDA9FF` / `#2B2350` |
| `approx` | `#0F7A68` | `#7ED9C0` |
| `chipPrimary` background / text | `#6A45F5` / `#FFFFFF` | `#A58BFF` / `#150D33` |
| `chip` background / border / text | `#FFFFFF` / `#DCD4EE` / `#241D3D` | `#241F36` / `#3D3556` / `#E4DEF5` |
| `chipDone` background / text | `#E2F6EF` / `#0D6E58` | `#173329` / `#86E0C3` |
| `slot` / `slotActive` | `#F1ECFF` / `#6A45F5` | `#2A2248` / `#A58BFF` |
| `plot1`–`plot6` | `#6A45F5` `#E8590C` `#0EA47A` `#D63384` `#E0A100` `#1C9BD8` | `#A58BFF` `#FF9461` `#3FD1A0` `#F27BB4` `#F5C451` `#5CC8F2` |

### 3.5 Semantic color rules

> [!IMPORTANT]
> **The `secondary` text rule.** In light modes, the `secondary` colors (`#E5553A`, `#FFB21E`, `#10B48A`) are used **only** for plots, icons, root markers, and highlight stripes. Whenever text or a badge is needed, use the dark counterparts stored in `secondaryText`: **`#B53A22` · `#945E00` · `#0A755A`** (≥ 5.4:1 on white). In dark modes, `secondary` may be used directly as a text color, so `secondaryText` equals `secondary`.

- **Integral area fill:** the matching plot color at **18%** opacity in light modes and **28%** in dark modes.
- **Plot palettes** are based on Okabe-Ito (color-vision-deficiency friendly), and the first series of each theme equals that theme's `primary`.
- **3D level curves** use the same banded palette language as the app icon.
- **Math color roles** (variables, constants, units, placeholders, errors) and **verdict badges** (proven, refuted, unknown) are derived tokens defined in the theme files; color values are never hard-coded in UI code (see [02-ui-and-2d-editor.md](02-ui-and-2d-editor.md) §5.2).

---

## 4. Typography

| Layer | Font | Why |
| :--- | :--- | :--- |
| UI | **Inter** (variable; `tnum`, `cv11`) | Full Turkish coverage (ı İ ğ ş ç ö ü), crisp at small sizes, tabular figures |
| 2D math | **STIX Two Math** (default) · **New Computer Modern Math** ("Classic TeX" option) | The OpenType MATH table sizes fractions, radicals, and integrals correctly |
| Code mode / CLI / large numbers | **JetBrains Mono** | Clear 0/O and 1/l distinction |

All fonts are openly licensed and **bundled with the application** (`assets/fonts`); there is no dependency on system fonts.

**Type scale (px)**

| Role | Size |
| :--- | :--- |
| Label | 12 |
| Chip | 13 (medium) |
| Body | 14 |
| Approx result | 15 (mono) |
| Math in input card | 20 |
| Math in input bar | 24 |
| Exact result | 28 |
| Welcome heading | 32 |

### 4.1 Decimal display

Decimal display is governed by a user setting (locked; see [ADR-0008](../adr/ADR-0008.md)):

| Setting | Display | Linear-input argument separator |
| :--- | :--- | :--- |
| `Auto` (default) | Follows the UI language: comma in Turkish (`≈ 4,8284`), dot in English (`≈ 4.8284`) | Follows the resolved decimal mark (below) |
| `Dot` | `≈ 4.8284` | `,` — e.g. `max(1, 5)` |
| `Comma` | `≈ 4,8284` | `;` — e.g. `max(1; 5)` |

- In the visual 2D editor there is no ambiguity: multi-argument functions are templates with separate slots.
- **Code mode, CLI, and MCP always use `.` as the decimal mark and `,` as the argument separator**, regardless of the setting, so output stays deterministic for AI agents and scripts.
- **Large numbers:** numbers longer than 12 digits are grouped in threes with a thin space (`1 234 567 890 123`), never with `.` or `,`, so grouping is unambiguous under both decimal marks.

---

## 5. Visual Language × Hybrid UX

### 5.1 Window layout

- **Top bar (42 px):** icon + `MathRix` + worksheet name | view switcher (`Split · Worksheet · Plot`) and `Ctrl+K` search with a single **Courses** button | compact switches `ℝ/ℂ` and `Degrees/Radians`, `Exact + Decimal ▾`, theme. Technical indicators appear only when needed, as a small pill.
- **Left: visual 2D keypad (~250 px):** tabs `Basic · Calculus · Algebra · Trig`. Keys contain only **insertable symbols and templates**; example expressions live in a "Quick try" strip. In narrow windows the keypad becomes a horizontal strip above the input bar.
- **Center: worksheet + hybrid input at the bottom.** The default mode is **Visual 2D**; one click switches to `</> Code mode` (with a live 2D preview).
- **Right: plot drawer (2D/3D, collapsible).** Roots are marked and labeled, the area under the curve is shaded for definite integrals, and differential equations get a damping slider (ζ).

### 5.2 Component rules

| Component | Visual rule |
| :--- | :--- |
| **Unsolved input card** | `card` background, 20 px math, `text` color. A small `muted` label on top (e.g. "#1 · Quadratic equation") |
| **Primary chip** | Filled `chipPrimary` pill, 28 px tall, `✦` on the left |
| **Secondary chip** | `chip` background + 1 px chip border |
| **Applied chip** | `chipDone` background + `✓`; the input card stays in place |
| **More ⋯** | Calm pill with a dashed border |
| **Result card** | 3 px `primary` stripe on the left · `= Exact result` badge (`exactBadge`) · Exact 28 px · Approx 15 px mono (`approx`) · `Show steps ▾` |
| **Step drawer** | `stepBg` background, numbered steps in the UI language, 2D math in every step |
| **2D template slot** | Empty: `slot` background with a dashed border (r = 6). Active: 1.5 px `slotActive` outline with a halo at 22% opacity. `Tab` and arrow keys move between slots |
| **Welcome screen** | Heading "Type something or tap an example" (32 px) and 4 large example cards: `840`, `x² − 4x + 2 = 0`, `∫₀² x² dx`, `y'' + 2y' + 5y = 0` |

### 5.3 Smart chip dictionary

Chips are deterministic and derived from the AST and type information only. Turkish labels are shown in parentheses as examples of the localized UI.

| Input type | Primary | Secondary | More ⋯ |
| :--- | :--- | :--- | :--- |
| Equation | **Solve for x** (x için çöz) | Plot in 2D · Factor | Discriminant · Vertex |
| Integer (`840`, `2027`) | **Is it prime?** (Asal mı?) | Prime factors · Divisors | GCD/LCM · Binary |
| Definite integral | **Evaluate** (Hesapla) | Show area on plot · Show steps | Indefinite integral |
| Differential equation | **Find general solution** (Genel çözümü bul) | Plot in 2D · Characteristic equation | Solve with initial condition |
| Function (`sin x`) | **Plot in 2D** (2D grafik çiz) | Differentiate · Integrate | Period · Zeros |

### 5.4 Shapes, shadows, and motion

- **Corner radii:** slot 6 · chip fully rounded · card 14 · panel 20 · icon squircle.
- **Shadows:**
  - Light mode: `0 1px 2px rgba(0,0,0,.05), 0 4px 12px rgba(0,0,0,.04)`
  - Dark mode: `0 1px 2px rgba(0,0,0,.32), 0 6px 16px rgba(0,0,0,.22)`
- **Motion (120 FPS):** chips appear staggered by 40 ms (160 ms each) · the result card slides in over 180 ms with `cubic-bezier(.16,1,.3,1)` · smooth scroll to the new card · long computations show a thin progress line and a `Cancel` button inside the card.
- **UI icons:** 1.5 px stroke, round caps (Lucide style). Mathematical symbols are always set in the math font and never drawn as icons.

---

## 6. Locked Stage 1 Decisions

- [x] **Brand:** `MathRix`; CLI command `mathrix`.
- [x] **App icon:** Porcelain M-Saddle with the coral saddle-point solution dot; final geometry produced by the pipeline in §2.2.
- [x] **Themes:** Defter (Light) as the signature default, plus Gökyüzü and Prizma; each with Light and Dark variants (6 WCAG-audited palettes).
- [x] **Typography:** Inter + STIX Two Math (New Computer Modern Math option) + JetBrains Mono.
- [x] **Decimal display:** user setting `Auto | Dot | Comma`; Code mode, CLI, and MCP always use `.` (see §4.1 and [ADR-0008](../adr/ADR-0008.md)).
- [x] **UI languages:** English and Turkish (`locales/en.toml`, `locales/tr.toml`), extensible to further locales.
