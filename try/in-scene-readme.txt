Things to take hold of in the 3D scene

See it
  python3 -m http.server 8000     in this folder, then open http://localhost:8000

Put a project in
  A project is a folder with scene.jsonc, the parts/ that `orbe add` writes, the built program, and
  things.jsonc beside the scene.
  python3 add-project.py <project folder> "Its name"
  Then open viewer.html?project=my-<folder name>. Run it again after a change.
  With orbe on the PATH it runs `orbe check` first.

Write a things.jsonc
  guide-ready.md    with ready-made things
  guide-own.md      with things of simple shapes
  senses.jsonc      what each part senses, which the page and the check read

Check it, with no browser
  node check.mjs <project folder>

Try it, with a browser
  npm install playwright && npx playwright install chromium
  node judge.mjs <project folder> [folder for the result]
  It moves each thing from end to end by touch at 416 x 572 and by mouse at 1280 x 800. It writes
  judged.json and three pictures, and ends with 0 when all is right.

Node 22 or later.
