await app.waitFor({ role: "heading", name: "Dictation", timeout_ms: 10000 });
const { tree_markdown: tree } = await app.getState({
  max_elements: 400,
  include_screenshot: false,
});
return {
  headings: tree.match(/AXHeading "[^"]+"/g),
  status: tree.match(/AXGroup "Conch status"\n.*/)?.[0],
};
