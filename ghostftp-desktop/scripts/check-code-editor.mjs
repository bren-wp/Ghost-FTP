import assert from "node:assert/strict";
import "./check-code-search.mjs";
import "./check-editor-single-flight.mjs";
import fs from "node:fs";
import ts from "typescript";
const raw=fs.readFileSync(new URL("../src/lib/codeSyntax.ts",import.meta.url),"utf8");
const js=ts.transpileModule(raw,{compilerOptions:{module:ts.ModuleKind.ESNext,target:ts.ScriptTarget.ES2022}}).outputText;
const {languageForFile,tokenizeCode}=await import("data:text/javascript;base64,"+Buffer.from(js).toString("base64"));
for(const [path,lang] of [["code.php","php"],["code.js","javascript"],["index.html","html"],["site.css","css"],["README.txt","text"]])assert.equal(languageForFile(path),lang);
for(const language of ["php","javascript","html","css","text"]){
 const s='<script> alert("&"); </script> // comment';
 assert.equal(tokenizeCode(s,language).map(t=>t.text).join(""),s);
}
console.log("PHP, JS, HTML and CSS highlighting preserves untrusted source text.");

// Git checkout may use CRLF on Windows. Keep source-contract checks platform-independent.
const editorSource = fs.readFileSync(new URL("../src/components/BuiltinCodeEditor.tsx", import.meta.url), "utf8").replace(/\r\n/g, "\n");
assert.ok(editorSource.includes("saveInFlight.current||writing"), "no overlapping unacknowledged writes");
assert.ok(editorSource.includes("saveInFlight.current=true;"), "lock before IPC");
assert.ok(editorSource.includes("const receipt=await ipc.editorWriteText(id,content);"), "await the operation-specific native receipt");
assert.ok(editorSource.includes("setRemoteConfirmed(receipt.remoteConfirmed)"), "only native verified receipt confirms remote save");
assert.ok(!editorSource.includes("lastSavedAt"), "timestamp events cannot acknowledge a built-in save");
assert.ok(editorSource.includes("finally{saveInFlight.current=false;setWriting(false);}"), "failed local write remains retryable");
assert.ok(editorSource.includes('!loaded?"Not loaded"'), "failed read cannot show Saved");

const closeStart = editorSource.indexOf("  const close=useCallback");
const closeEnd = editorSource.indexOf("  useDialog(panel", closeStart);
assert.ok(closeStart >= 0 && closeEnd > closeStart);
const closeSource = editorSource.slice(closeStart, closeEnd);
assert.ok(!closeSource.includes("editorWriteText"), "close must never modify the watched upload copy");
assert.ok(closeSource.includes("!retry&&loaded\n      ?ipc.editorWriteDraft"), "flush loaded drafts even after undo returns to clean state");
assert.ok(closeSource.indexOf("void persist.then") < closeSource.indexOf("if(!await stop(id))"), "close only after draft persistence succeeds");
assert.ok(closeSource.includes("closeCheckpoint.current===id"), "retry close without writing to a closing native session");
assert.ok(closeSource.indexOf("closeCheckpoint.current=id") < closeSource.indexOf("if(!await stop(id))"), "record durable draft before stop");
assert.ok(editorSource.includes("disabled={!loaded||writing||closePrepared}"), "freeze input after close checkpoint");
assert.ok(closeSource.indexOf("closeInFlight.current=true") < closeSource.indexOf("ipc.editorWriteDraft"), "reserve close synchronously");
assert.ok(closeSource.includes("closeInFlight.current=false;setWriting(false)"), "release close lock on failure");
assert.ok(editorSource.includes("closeInFlight.current||saveInFlight.current||writing"), "save must not overlap close");
console.log("Editor close recovery source contracts verified.");

/* Exercise the actual close callback with controlled IPC outcomes, rather
 * than duplicating its implementation in a test. No native UI is claimed. */
const closeModule = [
  "export function makeClose(deps) {",
  "const {id,dirty,writing,loaded,stop,content,closeInFlight,saveInFlight,closeCheckpoint,draftGeneration,setWriting,setError,setClosePrepared,ipc,window,messageOf}=deps;",
  "const useCallback = callback => callback;",
  closeSource,
  "return close;",
  "}",
].join("\n");
const {makeClose}=await import("data:text/javascript;base64,"+Buffer.from(closeModule).toString("base64"));
const settle=()=>new Promise(resolve=>setImmediate(resolve));
const calls=[];
let failDraft=true,stopOK=false,prepared=false,error=null;
const deps={
  id:"edit-1",dirty:true,writing:false,loaded:true,content:"latest text",
  closeInFlight:{current:false},saveInFlight:{current:false},
  closeCheckpoint:{current:null},draftGeneration:{current:0},
  setWriting:()=>{},setError:value=>{error=value;},
  setClosePrepared:value=>{prepared=value;},
  messageOf:e=>e.message,
  window:{confirm:()=>{calls.push("confirm");return true;}},
  ipc:{editorWriteDraft:async(id,generation,content)=>{
    calls.push(["draft",id,generation,content]);
    if(failDraft)throw new Error("disk full");
  }},
  stop:async id=>{calls.push(["stop",id]);return stopOK;},
};
const close=makeClose(deps);
close();close();
await settle();
assert.deepEqual(calls,["confirm",["draft","edit-1",1,"latest text"]]);
assert.equal(error,"disk full");
assert.equal(prepared,false);
assert.equal(deps.closeCheckpoint.current,null);
assert.equal(deps.closeInFlight.current,false);

failDraft=false;
calls.length=0;
close();close();
await settle();
assert.deepEqual(calls,["confirm",["draft","edit-1",2,"latest text"],["stop","edit-1"]]);
assert.equal(prepared,true);
assert.equal(deps.closeCheckpoint.current,"edit-1");
assert.match(error,/Retry Close/);

stopOK=true;
calls.length=0;
close();close();
await settle();
assert.deepEqual(calls,[["stop","edit-1"]],"retry must not touch the closing native session's draft");
assert.equal(error,null);
assert.equal(deps.closeInFlight.current,false);
console.log("Editor close failure, checkpoint and stop retry callback verified.");
