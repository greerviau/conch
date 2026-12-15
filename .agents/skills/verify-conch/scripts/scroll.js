// Adds mappings until the list scrolls, then fails unless scrolling moves the list alone.
const click = async (name) => {
  await app.click({ role: "button", name });
  await cua.sleep(200);
};
const top = async (role, name) =>
  (await app.query({ role, name }))[0].frame.y;
const tops = async () => ({
  heading: await top("heading", "Vocabulary"),
  tabs: await top("button", "Repositories"),
  add: await top("button", "Add mapping"),
});
await click("Vocabulary");
await click("Mappings");
for (let i = 0; i < 14; i++) {
  await click("Add mapping");
  await app.typeText(`phrase ${i}`);
}
const fixed = await tops();
const last = await top("textfield", "Spoken phrase");
await app.scroll(
  { role: "textfield", name: "Spoken phrase", nth: 12 },
  "up",
  20,
);
await cua.sleep(500);
const after = await tops();
const moved = (await top("textfield", "Spoken phrase")) - last;
await click("Discard changes");
if (JSON.stringify(after) !== JSON.stringify(fixed))
  throw new Error(`The controls moved: ${JSON.stringify({ fixed, after })}`);
if (moved < 100) throw new Error(`The list moved ${moved} px`);
return { fixed, moved };
