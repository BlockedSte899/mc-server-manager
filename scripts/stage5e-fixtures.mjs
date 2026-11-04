// Offline fixture writer + independent small-ZIP/hash verifier. No npm, Java,
// network, portals or user files. All data stays under .opencode/tmp/.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import zlib from 'node:zlib';
const base = path.resolve('.opencode/tmp/stage5e-mcp');
const hash = (bytes, algorithm='sha256') => crypto.createHash(algorithm).update(bytes).digest('hex');
const crc = bytes => { let c=0xffffffff; for(const b of bytes){c^=b; for(let k=0;k<8;k++) c=(c>>>1)^((c&1)?0xedb88320:0);} return (c^0xffffffff)>>>0; };
function zip(entries) {
  const local=[], central=[]; let offset=0;
  for(const [name, value] of entries) {
    const n=Buffer.from(name), b=Buffer.isBuffer(value)?value:Buffer.from(value), sum=crc(b);
    const l=Buffer.alloc(30); l.writeUInt32LE(0x04034b50); l.writeUInt16LE(20,4); l.writeUInt16LE(0x800,6); l.writeUInt32LE(sum,14); l.writeUInt32LE(b.length,18); l.writeUInt32LE(b.length,22); l.writeUInt16LE(n.length,26);
    const c=Buffer.alloc(46); c.writeUInt32LE(0x02014b50); c.writeUInt16LE(0x314,4); c.writeUInt16LE(20,6); c.writeUInt16LE(0x800,8); c.writeUInt32LE(sum,16); c.writeUInt32LE(b.length,20); c.writeUInt32LE(b.length,24); c.writeUInt16LE(n.length,28); c.writeUInt32LE((0o100644*65536)>>>0,38); c.writeUInt32LE(offset,42);
    local.push(l,n,b);central.push(c,n);offset+=l.length+n.length+b.length;
  }
  const directory=Buffer.concat(central), end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);end.writeUInt32LE(directory.length,12);end.writeUInt32LE(offset,16);
  return Buffer.concat([...local,directory,end]);
}
function write(rel, bytes) {const p=path.join(base,rel);fs.mkdirSync(path.dirname(p),{recursive:true});fs.writeFileSync(p,bytes);}
function sourceHashes() {const result={};function walk(dir){for(const e of fs.readdirSync(dir,{withFileTypes:true})){const p=path.join(dir,e.name);if(e.isDirectory())walk(p);else if(e.isFile())result[path.relative(base,p)]=hash(fs.readFileSync(p));else throw Error('Unexpected fixture link');}}walk(path.join(base,'servers/paper-fixture'));walk(path.join(base,'servers/fabric-fixture'));return result;}
function readZip(file) {
  const bytes=fs.readFileSync(file);if(bytes.length>16*1024*1024)throw Error('Fixture exports must be small');const end=bytes.length-22;if(bytes.readUInt32LE(end)!==0x06054b50)throw Error('Expected uncommented small fixture ZIP');let at=bytes.readUInt32LE(end+16);const count=bytes.readUInt16LE(end+10), entries=new Map();
  for(let i=0;i<count;i++) {if(bytes.readUInt32LE(at)!==0x02014b50)throw Error('Central signature');const method=bytes.readUInt16LE(at+10), sum=bytes.readUInt32LE(at+16), compressed=bytes.readUInt32LE(at+20), expanded=bytes.readUInt32LE(at+24), length=bytes.readUInt16LE(at+28), extra=bytes.readUInt16LE(at+30), comment=bytes.readUInt16LE(at+32), local=bytes.readUInt32LE(at+42);const name=bytes.subarray(at+46,at+46+length).toString('utf8');if(entries.has(name))throw Error('Duplicate member');const start=local+30+bytes.readUInt16LE(local+26)+bytes.readUInt16LE(local+28), raw=bytes.subarray(start,start+compressed);const data=method===0?raw:method===8?zlib.inflateRawSync(raw,{maxOutputLength:16*1024*1024}):null;if(!data||data.length!==expanded||crc(data)!==sum)throw Error('Size/CRC/compression mismatch');entries.set(name,data);at+=46+length+extra+comment;}
  return entries;
}
if(process.argv[2]==='--verify') {
  const requested=path.resolve(process.argv[3]??'');const exportsRoot=fs.realpathSync(path.join(base,'servers/exports'))+path.sep;
  if(!fs.realpathSync(requested).startsWith(exportsRoot))throw Error('Only own fixture exports may be verified');
  const original=JSON.parse(fs.readFileSync(path.join(base,'protected.json'),'utf8'));if(JSON.stringify(sourceHashes())!==JSON.stringify(original))throw Error('Protected fixture source changed');
  const entries=readZip(requested), index=JSON.parse(entries.get('modrinth.index.json').toString());if(index.formatVersion!==1||index.game!=='minecraft'||index.files.length!==0)throw Error('Not a standard embedded MR index');if(index.mcsm.core!=='paper')throw Error('Paper core extension missing');const artifacts=index.mcsm.artifacts;if(artifacts.length!==3)throw Error('Expected 3 paper artifacts');
  for(const f of artifacts){const bytes=entries.get('server-overrides/'+f.path);if(!bytes||f.fileSize!==bytes.length||f.hashes.sha1!==hash(bytes,'sha1')||f.hashes.sha512!==hash(bytes,'sha512'))throw Error('Artifact integrity mismatch');if(!f.path.startsWith('plugins/'))throw Error('Wrong artifact folder');}
  if(entries.size!==artifacts.length+1||[...entries.keys()].some(n=>/server\.json|properties|secret|world|logs/.test(n)))throw Error('Non-artifact data leaked');
  console.log(JSON.stringify({verified:requested,core:index.mcsm.core,files:artifacts.length,sourceHashesUnchanged:true,names:[...entries.keys()]},null,2));
} else {
  if(fs.existsSync(base))throw Error('Fixture directory already exists: choose an isolated checkpoint or remove only your own fixture directory');fs.mkdirSync(base,{recursive:true});
  const jar=zip([['META-INF/MANIFEST.MF','Manifest-Version: 1.0\n']]);
  const metadata=(id,core,loader=null)=>({id,name:id,core,mc_version:'1.21.1',loader_version:loader,build:null,java:21,jar:'absent-never-run.jar',min_ram:512,max_ram:1024,created_at:'2026-11-02T00:00:00Z',is_proxy:false,source_url:null,warnings:[],jvm_preset:'auto',jvm_args:'',java_path:null,auto_start_on_boot:false,auto_restart_on_crash:false,auto_backup_days:0,auto_backup_keep:0,schedule:[]});
  for(const [id,core,loader] of [['paper-fixture','paper',null],['fabric-fixture','fabric','0.16.10']]){write(`servers/${id}/server.json`,JSON.stringify(metadata(id,core,loader),null,2));write(`servers/${id}/server.properties`,'motd=Offline fixture\nserver-port=25565\nmax-players=20\n');write(`servers/${id}/logs/latest.log`,'Fixture only — never start this server\n');write(`servers/${id}/private-secret.txt`,'fixture-only-do-not-export');}
  write('servers/paper-fixture/plugins/enabled.jar',jar);write('servers/paper-fixture/plugins/disabled.jar.disabled',jar);write('servers/paper-fixture/plugins/bundle.zip.disabled',zip([['fixture.txt','embedded ZIP, not recursively extracted']]));write('servers/fabric-fixture/mods/enabled.jar',jar);write('servers/fabric-fixture/mods/disabled.jar.disabled',jar);
  const mr={formatVersion:1,game:'minecraft',versionId:'fixture',name:'Offline MR fixture',dependencies:{minecraft:'1.21.1','fabric-loader':'0.16.10'},files:[]};
  write('packs/ordinary.mrpack',zip([['modrinth.index.json',JSON.stringify(mr)],['server-overrides/config/fixture.txt','offline inspector only']]));
  const cf={name:'Offline CF fixture',minecraft:{version:'1.20.1',modLoaders:[{id:'forge-1.20.1-47.2.0',primary:true}]},files:[],overrides:'overrides'};
  write('packs/ordinary-cf.zip',zip([['manifest.json',JSON.stringify(cf)],['overrides/config/fixture.txt','offline inspector only']]));
  write('packs/required-cf.zip',zip([['manifest.json',JSON.stringify({...cf,files:[{projectID:1,fileID:1}]})]]));
  const artifact={path:'mods/embedded.jar',fileSize:jar.length,hashes:{sha1:hash(jar,'sha1'),sha512:hash(jar,'sha512')},downloads:[],env:{client:'unsupported',server:'required'}};
  write('packs/legacy-embedded.mrpack',zip([['modrinth.index.json',JSON.stringify({...mr,files:[artifact]})],['minecraft/mods/embedded.jar',jar]]));
  write('packs/unsafe.zip',zip([['modrinth.index.json',JSON.stringify(mr)],['../escape-stage5e.txt','must never escape']]));
  write('packs/bad-hash.mrpack',zip([['modrinth.index.json',JSON.stringify({...mr,files:[{...artifact,hashes:{...artifact.hashes,sha1:'0'.repeat(40)}}]})],['mods/embedded.jar',jar]]));
  write('xdg-config/mc-server-manager/settings.json',JSON.stringify({servers_dir:path.join(base,'servers'),min_ram_default:512,max_ram_default:1024,lang:'en',theme:'dark',tray_enabled:false,notify_desktop:false,notify_on_start:false,notify_on_stop:false,notify_on_crash:false,notify_on_backup:false,curseforge_api_key:null,java_overrides:{}},null,2));
  for(const dir of ['home','xdg-data','xdg-cache'])fs.mkdirSync(path.join(base,dir),{recursive:true});write('protected.json',JSON.stringify(sourceHashes()));console.log(JSON.stringify({base,packs:path.join(base,'packs'),servers:path.join(base,'servers'),home:path.join(base,'home')},null,2));
}
