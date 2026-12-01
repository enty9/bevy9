import assert from "node:assert/strict";
import test from "node:test";
import { boneRows, defaultModelGraph, graphError, newState, removeState } from "../src/lib/modelAnimation.ts";

const source = {nodes: [{children:[1,3]}, {children:[2]}, {children:[]}, {children:[]}], skins:[{joints:[2,0]}], clips:[{duration:1}, {duration:2}]};

test("skin hierarchy includes spacer ancestors but excludes unrelated nodes", () => {
  assert.deepEqual(boneRows(source, 0), [{node:0,depth:0,joint:true}, {node:1,depth:1,joint:false}, {node:2,depth:2,joint:true}]);
});

test("deleting a state repairs both incoming links and initial index", () => {
  const states = [2,0,1].map((next,i) => ({...newState(`S${i}`), next}));
  const result = removeState({initial:2, states}, 1);
  assert.deepEqual(result.states.map(s => s.next), [1,null]);
  assert.equal(result.initial, 1);
});

test("event range follows longest blend input; unavailable clips and silent keys cannot be applied", () => {
  const graph = defaultModelGraph();
  const s = graph.states[0];
  s.inputs.push({clip:1, weight:.5});
  s.events.push({time:2, name:"", sound:"audio-uuid"});
  assert.equal(graphError(graph, source), null);
  s.inputs.pop();
  assert.match(graphError(graph, source), /timeline/);
  s.events[0] = {time:1, name:"", sound:null};
  assert.match(graphError(graph, source), /marker/);
  s.inputs[0].clip = 8;
  assert.match(graphError(graph, source), /clips/);
});
