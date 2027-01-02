# @orbe/brand

The Orbefab brand, and the pieces every page on orbefab.com shares. This is its source. A change here reaches each site with its next deploy.

## The mark

One thick ring and one orange dot. The ring alone is the icon. In the wordmark, the ring is the letter O.

- The ring is a circle of radius 100 with a stroke of 32, in a 320 by 320 box. The dot has radius 32 and sits at (221.6, 81.2).
- The ring takes the colour of the text around it, dark on light and light on dark. The dot is always `#e85d04`.
- The letters after the ring are RBEFAB, in Syne at weight 600. The ring nearly touches the R and never covers it.
- Keep the ring whole and in its own colours. The dot stays with the ring.
- Syne is for the wordmark only.
- Write the domain in lowercase, orbefab.com, and the simulator's name too, orbe.

`public/logo.svg` is the ring in dark ink, and `public/logo-white-bg.png` is the ring on white. On a page, use `Wordmark` or `Ring`, which follow the theme.

## The colours

| | Light | Dark |
| --- | --- | --- |
| Page | `#f4f4f1` | `#111216` |
| Text | `#17181c` | `#f3f2ee` |
| Quiet text | `#5d6068` | `#a4a7b0` |
| Card | `#ffffff` | `#1b1d23` |
| Panel | `#e9e8e2` | `#191b21` |
| Lines | `#dddcd6` | `#2c2f38` |

Orange, `#e85d04`, is the one accent, the same in both themes. It marks what to touch or what is on. A button with white text takes the darker `#c95103`, so the text stays easy to read. orbe's commands are dark in both themes. Its window is dark or light as the background in it is. Green `#1f9d55` and red `#d12b2b` only say what a check found.

A page opens in the visitor's own setting, light or dark, and a visitor's choice holds on every page.

## The type

Schibsted Grotesk is for text and titles. Titles are 600 or 650, set tight. JetBrains Mono is for commands and code. Both are served from `public/fonts`, as their Latin subsets.

## In code

An app serves `public/` at its root, imports `styles.css` into its own sheet, and puts `ThemeHead` in the page's head.

| Export | What it holds |
| --- | --- |
| `@orbe/brand/styles.css` | Tailwind 4 with the colours, the type and the base styles. |
| `@orbe/brand/screen.css` | The accent, the two faces and the colours of orbe's window, which are the dark theme's, with no Tailwind. `styles.css` imports it, and so does the 3D viewer. |
| `@orbe/brand/fonts/*` | A face's file, for a page that packs its fonts, as the viewer page `orbe open` serves does. |
| `@orbe/brand/mark` | `Ring` and `Wordmark`. |
| `@orbe/brand/theme` | `ThemeHead`, which sets the theme before the first paint, and `ThemeSwitch`, the button. |
| `@orbe/brand/header`, `@orbe/brand/footer` | The top and the end of a page. The app gives the links. |
| `@orbe/brand/message-card` | `MessageCard`, where a visitor says what to build and copies the message for their agent. The app gives the ideas. |
| `@orbe/brand/message` | The text of that message. |
| `@orbe/brand/agents` | The agents orbe works with, and their logos. |
| `@orbe/brand/picture` | `Picture`, an image that tries again once when it fails to load. |
| `@orbe/brand/classes` | `cn`, which joins classes, and the classes of the page's column and the focus ring. |

An element marked `data-js` needs JavaScript, and `ThemeHead` hides it where there is none.

## Licence

The files here are under MIT OR Apache-2.0, as the rest of this repo, except the fonts and the agents' logos. Syne, Schibsted Grotesk and JetBrains Mono are under the SIL Open Font License 1.1. Each licence is beside its font in `public/fonts`, and is served with it. [`src/logos/README.md`](src/logos/README.md) says where the agents' logos come from and whose marks they are.

## Trademark

Orbefab, the Orbefab name and the Orbefab logo, the ring with its dot, are trademarks. The licences above cover the files and grant no right to the trademarks. You may use the name to refer to Orbefab and to say truthfully that something works with it. Do not use the name or the logo for another product or service, or in a way that suggests Orbefab made, sponsors or endorses it, without written permission. A modified copy of the site or of `orbe` that you publish must not carry the logo or call itself Orbefab.
