require('reflect-metadata');
const { Module } = require('@nestjs/common');
const { NestFactory } = require('@nestjs/core');
const { ConditionalModule, ConfigModule, ConfigService, registerAs } = require('@nestjs/config');
const scenario = process.argv[2];
const options = {
  envFilePath: process.argv[3],
  cache: ['cache', 'mutate', 'mutate-validated'].includes(scenario),
  skipProcessEnv: ['skip', 'conditional'].includes(scenario),
  ignoreEnvVars: scenario === 'ignore-env-vars',
  expandVariables: ['expand', 'mutate', 'mutate-validated'].includes(scenario),
  override: scenario === 'override',
  isGlobal: scenario === 'feature',
};
if (['predefined', 'validated', 'async', 'mutate-validated'].includes(scenario)) options.validatePredefined = false;
if (['validated', 'mutate-validated'].includes(scenario)) {
  options.validate = value => ({
    ...value, CFG_TEST_FILE_ONLY: 'parsed-file', CFG_PORT: Number(value.CFG_PORT),
    ...(scenario === 'mutate-validated' ? {CFG_TYPED: Number(value.CFG_PORT)} : {}),
  });
}
if (scenario === 'async') {
  options.validate = async value => {
    await new Promise(resolve => setImmediate(resolve));
    return {...value, CFG_TEST_FILE_ONLY: 'async-file', CFG_PORT: Number(value.CFG_PORT)};
  };
}
class Root {}
const imports = [ConfigModule.forRoot(options)];
if (scenario === 'feature') imports.push(ConfigModule.forFeature(registerAs('db', () => ({host:'localhost'}))));
if (scenario === 'conditional') {
  class On {}
  class Off {}
  Module({providers:[{provide:'CONFIG_TEST_ON', useValue:true}]})(On);
  Module({providers:[{provide:'CONFIG_TEST_OFF', useValue:true}]})(Off);
  imports.push(ConditionalModule.registerWhen(On, env => env.CFG_TEST_FILE_ONLY === 'file-value'));
  imports.push(ConditionalModule.registerWhen(Off, 'CFG_FEATURE_DISABLED', {debug:false}));
}
Module({imports})(Root);
(async () => {
  const app = await NestFactory.createApplicationContext(Root, {logger:false, abortOnError:false});
  try {
    const cfg = app.get(ConfigService);
    const first = cfg.get('CFG_TEST_HOST_ONLY') ?? null;
    if (scenario !== 'async') process.env.CFG_TEST_HOST_ONLY = 'updated';
    const get = key => cfg.get(key) ?? null;
    let conditional = null;
    if (scenario === 'conditional') {
      const exists = token => { try { return app.get(token) === true; } catch { return false; } };
      conditional = [exists('CONFIG_TEST_ON'), exists('CONFIG_TEST_OFF')];
    }
    let mutation = null;
    if (['mutate', 'mutate-validated'].includes(scenario)) {
      const changes = [];
      const subscriber = cfg.changes$.subscribe(event => changes.push({...event, oldValue: event.oldValue ?? null}));
      const before = get('CFG_CHAIN');
      cfg.set('CFG_TEST_FILE_ONLY', 'changed');
      cfg.set('CFG_PORT', 4201);
      cfg.set('db.replicas[0].host', 'secondary');
      subscriber.unsubscribe();
      mutation = {
        before, after: get('CFG_CHAIN'), fixed: get('CFG_FIXED'), typed: get('CFG_TYPED'),
        path: get('db.replicas[0].host'), changes,
      };
    }
    console.log(JSON.stringify({conditional, mutation,
      first, after: get('CFG_TEST_HOST_ONLY'), file: get('CFG_TEST_FILE_ONLY'),
      processFile: process.env.CFG_TEST_FILE_ONLY ?? null, partial: get('db.host'),
      literal: get('CFG_LITERAL'), quoted: get('CFG_QUOTED'), port: get('CFG_PORT'),
    }));
  } finally { await app.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
