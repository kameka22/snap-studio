// node scripts/test-library.js — the model libraries added to Explore: address, name, duplicates, storage.
const assert = require("assert");
const L = require("../ui/library-logic.js");

// An address as typed: "https://" added, http(s) only, a real host.
assert.equal(L.libUrl("printables.com"), "https://printables.com/");
assert.equal(L.libUrl("  www.thingiverse.com/search?q=vase "), "https://www.thingiverse.com/search?q=vase");
assert.equal(L.libUrl("//models.example"), "https://models.example/");
assert.equal(L.libUrl("http://models.example/a"), "http://models.example/a");
assert.equal(L.libUrl("HTTPS://Models.Example"), "https://models.example/");
assert.equal(L.libUrl("http://localhost:8080"), "http://localhost:8080/");
assert.equal(L.libUrl("https://192.168.1.20/models"), "https://192.168.1.20/models");
for (const bad of ["", "   ", null, undefined, "ftp://models.example", "file:///etc/passwd", "javascript:alert(1)", "https://user:pw@models.example", "https://user@models.example", "vase", "https://", "http://exa mple.com"]) {
  assert.equal(L.libUrl(bad), null, `refused: ${bad}`);
}

// Its name: the one given, else its host.
assert.equal(L.libName("  Mes modèles ", "https://x.example/"), "Mes modèles");
assert.equal(L.libName("", "https://www.printables.com/model/1"), "printables.com");
assert.equal(L.libName(undefined, "https://cults3d.com/"), "cults3d.com");

// One page, however written.
assert.ok(L.libSamePage("https://www.printables.com/", "http://printables.com"));
assert.ok(L.libSamePage("https://printables.com/model/", "https://printables.com/model?x=1#top"));
assert.ok(!L.libSamePage("https://printables.com/", "https://printables.com/model"));
assert.ok(!L.libSamePage("https://printables.com/", "https://makerworld.com/"));
assert.ok(!L.libSamePage("not a url", "not a url"));

// A site already there, built-in or added; the one renamed aside.
const sites = [
  { id: "printables", url: "https://www.printables.com/" },
  { id: "custom-a", url: "https://cults3d.com/" },
];
assert.equal(L.libFindSite("printables.com", sites), null, "an address as typed is made a page's first");
assert.equal(L.libFindSite(L.libUrl("printables.com"), sites).id, "printables");
assert.equal(L.libFindSite("https://cults3d.com", sites).id, "custom-a");
assert.equal(L.libFindSite("https://cults3d.com", sites, "custom-a"), null);
assert.equal(L.libFindSite("https://myminifactory.com", sites), null);

// What is kept: valid entries only, as sites; written back without extras.
const kept = L.libReadCustom(
  JSON.stringify([
    { id: "custom-1a-2b", name: " Cults ", url: "https://cults3d.com/" },
    { id: "custom-d", name: "Desc", url: "https://d.example/", description: "  Models &  more " },
    { id: "custom-e", name: "Empty", url: "https://e.example/", description: "" },
    { id: "custom-f", name: "Long", url: "https://f.example/", description: "x".repeat(400) },
    { id: "custom-x", name: "", url: "https://a.example/" },
    { id: "printables", name: "P", url: "https://printables.com/" },
    { id: "custom-y", name: "Y", url: "javascript:alert(1)" },
    { id: "custom-z", name: "Z" },
    null,
  ])
);
assert.deepEqual(kept[0], { id: "custom-1a-2b", name: "Cults", url: "https://cults3d.com/", custom: true, hub: "library" }, "never read: no description");
assert.equal(kept[1].description, "Models &  more", "trimmed");
assert.equal(kept[2].description, "", "read, none: kept empty (not read again)");
assert.equal(kept[3].description.length, 300, "at most two lines' worth");
assert.equal(kept.length, 4);
assert.deepEqual(L.libReadCustom("not json"), []);
assert.deepEqual(L.libReadCustom('{"a":1}'), []);
assert.deepEqual(L.libReadCustom(null), []);
assert.equal(L.libWriteCustom(kept.slice(0, 3)), '[{"id":"custom-1a-2b","name":"Cults","url":"https://cults3d.com/"},{"id":"custom-d","name":"Desc","url":"https://d.example/","description":"Models &  more"},{"id":"custom-e","name":"Empty","url":"https://e.example/","description":""}]');
assert.deepEqual(L.libReadCustom(L.libWriteCustom(kept)), kept, "read back as written");

console.log("library: ok");
