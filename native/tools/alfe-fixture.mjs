// Deterministic loopback-only OpenAI fixture for the opted-in desktop smoke.
// It receives the application's real requests; no GUI state is injected.
import http from 'node:http';
import fs from 'node:fs';
import assert from 'node:assert/strict';

const option = name => {
  const index = process.argv.indexOf(name);
  return index < 0 ? undefined : process.argv[index + 1];
};
const revealText = Array.from({ length: 14 }, (_, index) =>
  `${index + 1}. Проверка экипировки сохраняет точные названия предметов, параметры персонажа и порядок действий. ` +
  'Сравните точность, критический рейтинг и скорость перед выбором следующего улучшения. ' +
  'Каждый результат должен оставаться доступным после переключения разговора и повторного открытия окна.'
).join('\n\n');
const secondText = 'Второй разговор открыт. История первого разговора сохранена отдельно.';
const purchaseText = 'Две отдельные копии предмета куплены и помещены в сумку активного персонажа.';
const state = { requests: [], tool_results: 0, delayed_inflight: 0, delayed_closed: 0, delayed_finished: 0, race_attempts: 0, augment_result: null };
const log = event => {
  const entry = { at: new Date().toISOString(), ...event };
  state.requests.push(entry);
  const path = option('--log');
  if (path) fs.appendFileSync(path, `${JSON.stringify(entry)}\n`);
};
const answer = content => ({ choices: [{ finish_reason: 'stop', message: { role: 'assistant', content } }] });
const tool = (id, name, args) => ({ choices: [{ finish_reason: 'tool_calls', message: {
  role: 'assistant', content: null,
  tool_calls: [{ id, type: 'function', function: { name, arguments: JSON.stringify(args) } }],
} }] });
const purchase = id => tool(id, 'prepare_actions', { actions: [{ type: 'buy', item: 0, quantity: 2 }] });

const server = http.createServer(async (request, response) => {
  const json = (body, status = 200) => {
    response.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8' });
    response.end(JSON.stringify(body));
  };
  if (request.method === 'GET' && request.url === '/state') return json(state);
  if (request.method === 'GET' && request.url === '/v1/models') {
    return json({ data: [{ id: 'fixture', owned_by: 'local-smoke' }] });
  }
  if (request.method !== 'POST' || request.url !== '/v1/chat/completions') return json({ error: 'Unexpected fixture route' }, 404);
  try {
    let raw = '';
    for await (const chunk of request) raw += chunk;
    const body = JSON.parse(raw);
    assert.equal(body.model, 'fixture');
    assert.equal(body.stream, false);
    assert.ok(Array.isArray(body.tools) && body.tools.length > 0);
    const latestUser = body.messages.findLast(message => message.role === 'user')?.content ?? '';
    const last = body.messages.at(-1);
    const groundedBuild = body.tools.find(tool =>
      ['prepare_requested_build', 'simulate_requested_build', 'preview_current_refit', 'apply_current_refit'].includes(tool.function?.name));
    const marker = /SMOKE_[A-Z]+/.exec(latestUser)?.[0] ?? (groundedBuild ? 'SMOKE_BUILD' : 'SMOKE_UNKNOWN');
    if (groundedBuild) {
      const schema = groundedBuild.function.parameters;
      const inputs = Object.fromEntries(schema.required.map(key => {
        const property = schema.properties[key];
        assert.ok(Array.isArray(property.enum) && property.enum.length === 1, `Expected one resolved value for ${key}`);
        return [key, property.enum[0]];
      }));
      assert.equal(typeof inputs.discipline, 'string');
      log({ marker, last_role: last?.role, tool_call_id: last?.tool_call_id ?? null, grounded_tool: groundedBuild.function.name, inputs });
      return json(tool('smoke-grounded-build', groundedBuild.function.name, inputs));
    }
    log({ marker, last_role: last?.role, tool_call_id: last?.tool_call_id ?? null });
    if (marker === 'SMOKE_AUGMENTS') {
      const results = Object.fromEntries(body.messages.filter(message => message.role === 'tool').map(message => [message.tool_call_id, JSON.parse(message.content)]));
      if (!results['augment-search']) return json(tool('augment-search', 'search_catalog', { query: 'Advanced Accuracy Augment 74', category: 'augment', rating: 286, limit: 10 }));
      if (!results['augment-read']) return json(tool('augment-read', 'read_character', {}));
      const item = results['augment-search'].items[0].item;
      if (!results['augment-buy']) return json(tool('augment-buy', 'prepare_actions', { actions: [{ type: 'buy', item, quantity: 2 }] }));
      const purchase = results['augment-buy'];
      if (purchase.error) throw new Error(purchase.error);
      const parent = purchase.character.equipment.find(slot => slot.slot === 0).item;
      const boughtIds = purchase.facts[0].ids;
      if (!results['augment-install']) return json(tool('augment-install', 'prepare_actions', { actions: [{ type: 'install', parent_id: parent.id, modification_id: boughtIds[0] }] }));
      const installed = results['augment-install'];
      if (installed.error) throw new Error(installed.error);
      state.augment_result = { item, bought_ids: boughtIds, parent_id: parent.id, character: installed.character };
      return json(answer('Куплены два аугмента. Один установлен в шлем, второй остался в сумке.'));
    }
    if (last?.role === 'tool') {
      state.tool_results++;
      if (marker === 'SMOKE_DELETEDELAY') return json(answer('Two separate item copies were purchased.'));
      return json(answer(marker === 'SMOKE_SAVE' ? 'Укажите имя для сохранения билда.' : purchaseText));
    }
    if (marker === 'SMOKE_RACE') state.race_attempts++;
    if (marker === 'SMOKE_RACE' && state.race_attempts > 1) return json(purchase('race-buy'));
    if (marker === 'SMOKE_CANCEL' || marker === 'SMOKE_RACE' || marker === 'SMOKE_DELETEDELAY') {
      state.delayed_inflight++;
      let completed = false;
      response.on('close', () => {
        if (!completed) {
          state.delayed_inflight--;
          state.delayed_closed++;
        }
      });
      setTimeout(() => {
        if (response.destroyed) return;
        completed = true;
        state.delayed_inflight--;
        state.delayed_finished++;
        json(purchase('cancelled-buy'));
      }, 3000).unref();
      return;
    }
    if (marker === 'SMOKE_BUY') return json(purchase('smoke-buy'));
    if (marker === 'SMOKE_DELETE') return json(answer('This conversation has its own saved history.'));
    if (marker === 'SMOKE_SAVE') return json(tool('smoke-save', 'save_build', {}));
    return json(answer(marker === 'SMOKE_SECOND' ? secondText : revealText));
  } catch (error) {
    log({ error: String(error) });
    json({ error: String(error) }, 400);
  }
});

await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
const base = `http://127.0.0.1:${server.address().port}`;
const ready = { base_url: `${base}/v1`, state_url: `${base}/state`, reveal_text: revealText, second_text: secondText, purchase_text: purchaseText };
if (option('--ready')) fs.writeFileSync(option('--ready'), JSON.stringify(ready));

if (process.argv.includes('--self-test')) {
  const send = async (text, extra = [], tools = [{}]) => {
    const response = await fetch(`${base}/v1/chat/completions`, { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ model: 'fixture', stream: false, tools, messages: [{ role: 'user', content: text }, ...extra] }) });
    assert.equal(response.status, 200);
    return response.json();
  };
  try {
    assert.equal((await send('SMOKE_REVEAL')).choices[0].message.content, revealText);
    const buy = (await send('Купи SMOKE_BUY')).choices[0].message.tool_calls[0];
    assert.equal(buy.function.name, 'prepare_actions');
    assert.deepEqual(JSON.parse(buy.function.arguments), { actions: [{ type: 'buy', item: 0, quantity: 2 }] });
    assert.equal((await send('Купи SMOKE_BUY', [{ role: 'tool', tool_call_id: buy.id, content: '{}' }])).choices[0].message.content, purchaseText);
    assert.equal((await send('Сохрани SMOKE_SAVE')).choices[0].message.tool_calls[0].function.name, 'save_build');
    for (const [name, inputs] of [
      ['prepare_requested_build', { discipline: 'Shield Tech/Shield Specialist', augments: 'lowest' }],
      ['simulate_requested_build', { discipline: 'Vengeance/Vigilance', augments: 'lowest', guild: 'alacrity', gcd: '1.3' }],
      ['preview_current_refit', { discipline: 'Vengeance/Vigilance', locked_slots: [10, 11], priority: 'lowest_cost' }],
      ['apply_current_refit', { discipline: 'Vengeance/Vigilance', priority: 'fewest_changes' }],
    ]) {
      const schema = { type: 'object', additionalProperties: false, required: Object.keys(inputs),
        properties: Object.fromEntries(Object.entries(inputs).map(([key, value]) => [key, { type: Array.isArray(value) ? 'array' : 'string', enum: [value] }])) };
      const call = (await send('SMOKE_BUILD', [], [{ type: 'function', function: { name, parameters: schema } }])).choices[0].message.tool_calls[0];
      assert.equal(call.function.name, name);
      assert.deepEqual(JSON.parse(call.function.arguments), inputs);
    }
    const controller = new AbortController();
    const request = fetch(`${base}/v1/chat/completions`, { method: 'POST', signal: controller.signal,
      body: JSON.stringify({ model: 'fixture', stream: false, tools: [{}], messages: [{ role: 'user', content: 'Купи SMOKE_CANCEL' }] }) });
    await new Promise(resolve => setTimeout(resolve, 50));
    controller.abort();
    await assert.rejects(request);
    await new Promise(resolve => setTimeout(resolve, 50));
    assert.equal(state.delayed_closed, 1);
    assert.equal(state.tool_results, 1);
    console.log('Alfe fixture self-test passed: plain text, purchase/tool result, typed build/preview inputs, save, cancelled delayed request.');
  } finally {
    server.closeAllConnections();
    server.close();
  }
}
