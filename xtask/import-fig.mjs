// Read the pinned npm archive as data. Only Acorn parses JS. Never import a spec.
import { parse } from 'acorn'
import { mkdirSync, writeFileSync, readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { gunzipSync } from 'node:zlib'
import { fileURLToPath } from 'node:url'

const version = '2.675.0'
const sha512 = 'G6peK+GJyr0UceMV/oo4jo4fCmbKTbIe3Bhaso3M0Holwy69iLGW+uTbGdWdg1COeQZATZIPubdIUJb1GufJrA=='
const archive = readFileSync(process.argv[2])
if (createHash('sha512').update(archive).digest('base64') !== sha512) throw Error('Unexpected Fig archive')
const tar = gunzipSync(archive)
const files = new Map()
for (let start = 0; start + 512 <= tar.length;) {
  const path = tar.toString('utf8',start,start+100).split('\0')[0]
  if (!path) break
  const size = parseInt(tar.toString('ascii',start+124,start+136),8)
  if (!Number.isSafeInteger(size) || size < 0 || size > tar.length - start - 512) throw Error('Bad tar')
  files.set(path, tar.toString('utf8',start+512,start+512+size))
  start += 512 + Math.ceil(size/512)*512
}
const output = fileURLToPath(new URL('../specs/fig/',import.meta.url))
mkdirSync(output,{recursive:true})
writeFileSync(output+'LICENSE',files.get('package/LICENSE'))
const versions = {az:'2.53.0',heroku:'8.6.0',infracost:'0.10.0',shopify:'3.0.0',fig:'2.0.0'}
const list = value => Array.isArray(value) ? value : value == null ? [] : [value]
const safe = s => typeof s === 'string' && s && !/[\x00-\x1f\x7f-\x9f]/.test(s)
const names = s => list(s).filter(safe)
const desc = obj => typeof obj?.description === 'string' ? obj.description.replace(/\s+/g,' ').trim().slice(0,150).replace(/[\uD800-\uDBFF]$/, '') : ''
// A deliberately small expression interpreter, with no JS calls or prototype access.
function extract(source) {
  const vars = new Map(), factories = new Map()
  let answer
  const value = (x,depth=0) => {
    if (!x || depth>70) return
    const get = e => value(e,depth+1)
    switch (x.type) {
      case 'Literal': return x.value
      case 'Identifier': return vars.get(x.name)
      case 'TemplateLiteral': {
        const parts=x.expressions.map(get)
        if(parts.every(s=>typeof s==='string'))return x.quasis.map((q,i)=>q.value.cooked+(parts[i]??'')).join('')
        break
      }
      case 'UnaryExpression': if (x.operator==='!') return !get(x.argument); break
      case 'ArrayExpression': return x.elements.flatMap(e => e?.type==='SpreadElement' ? list(get(e.argument)) : [get(e)])
      case 'ObjectExpression': {
        const obj=Object.create(null)
        for(const p of x.properties) {
          if(p.type==='SpreadElement') { Object.assign(obj,get(p.argument)); continue }
          const k=p.computed ? get(p.key) : p.key.name ?? p.key.value
          if(k==='generators'||k==='generateSpec'||k==='script'||k==='custom') obj.dynamic=true
          else if(k && !['__proto__','constructor','prototype'].includes(k)) obj[k]=get(p.value)
        }
        return obj
      }
      case 'MemberExpression': {
        const obj=get(x.object),k=x.computed?get(x.property):x.property.name
        if(obj && Object.hasOwn(obj,k)) return obj[k]
        break
      }
      case 'ArrowFunctionExpression': case 'FunctionExpression': {
        if(x.params.length===0) return get(x.body.type==='BlockStatement'?x.body.body.find(p=>p.type==='ReturnStatement')?.argument:x.body)
        break
      }
      case 'CallExpression': {
        const f=factories.get(x.callee.name)
        if (!f || f.body.type!=='ObjectExpression') break
        const prev=new Map(vars)
        for(const [i,p] of f.params.entries()) vars.set(p.name??p.left?.name,get(x.arguments[i]??p.right))
        const result=get(f.body)
        vars.clear()
        for(const [k,v] of prev) vars.set(k,v)
        return result
      }
    }
  }
  for(const stmt of parse(source,{ecmaVersion:'latest',sourceType:'module'}).body) {
    if(stmt.type==='VariableDeclaration') for(const decl of stmt.declarations) {
      if(decl.init?.type==='ArrowFunctionExpression') factories.set(decl.id.name,decl.init)
      vars.set(decl.id.name,value(decl.init))
    }
    if(stmt.type==='ExportNamedDeclaration') for(const s of stmt.specifiers) if(s.exported.name==='default') answer=vars.get(s.local.name)
    if(stmt.type==='ExportDefaultDeclaration') answer=value(stmt.declaration)
  }
  return answer
}
const index=extract(files.get('package/build/index.js'))
const specs = new Map()
const rows = new Map()
const optionIds = new Map()
function intern(option) {
  const json=JSON.stringify(option)
  if(!optionIds.has(json)) optionIds.set(json,optionIds.size)
  return optionIds.get(json)
}
const skipped = []
const dynamic = new Set()
function argument(a,root) {
  if(!a) return
  const ts=[...list(a.template)]
  for(const gen of list(a.generators)) ts.push(...list(gen?.template))
  if(a.dynamic) dynamic.add(root)
  const values=list(a.suggestions).flatMap(v => names(typeof v==='string'?v:v?.name).map(n=>[n,desc(v)]))
  return {name:names(a.name)[0],kind:a.isCommand?'command':ts.includes('filepaths')?'path':ts.includes('folders')?'dir':undefined,
    optional:a.isOptional||undefined,variadic:a.isVariadic||undefined,values:values.length?values:undefined}
}
function load(key) {
  if(!specs.has(key)) {
    const filename='package/build/'+key+(versions[key]?'/'+versions[key]:'')+'.js'
    const source=files.get(filename)
    specs.set(key,source && extract(source))
  }
  return specs.get(key)
}
function walk(obj,path,root,ancestors=new Set()) {
  if(!obj || typeof obj!=='object' || path.length>16 || ancestors.has(obj)) return false
  const key=path.join(' ')
  if(rows.has(key)) return true
  ancestors.add(obj)
  if(obj.dynamic) dynamic.add(root)
  const children=[]
  const options=[]
  for(const opt of list(obj.options)) {
    const n=names(opt?.name)
    if(!n.length || opt.hidden)continue
    const args=list(opt.args).map(a=>argument(a,root)).filter(Boolean)
    const conflicts=names(opt.exclusiveOn),requires=names(opt.dependsOn)
    options.push({names:n,desc:desc(opt)||undefined,args:args.length?args:undefined,
      conflicts:conflicts.length?conflicts:undefined,requires:requires.length?requires:undefined,
      repeat:!!opt.isRepeatable||undefined,persistent:opt.isPersistent||undefined,
      separator:opt.requiresSeparator===true?'=':names(opt.requiresSeparator)[0]})
  }
  for (const c of list(obj.subcommands)) {
    const n=names(c?.name).filter(s=>!/[\s/]/.test(s))
    if(!n.length || c.hidden) continue
    const child=(typeof c.loadSpec==='string' && load(c.loadSpec)) || c
    if(walk(child,[...path,n[0]],root,ancestors)) children.push([n,desc(c)||desc(child)])
  }
  ancestors.delete(obj)
  const args=list(obj.args).map(a=>argument(a,root)).filter(Boolean)
  rows.set(key,{desc:desc(obj)||undefined,options:options.length?options.map(intern):undefined,children:children.length?children:undefined,args:args.length?args:undefined})
  return true
}
const roots=index.filter(n=>n!=='-' && !n.includes('/') && !n.startsWith('@'))
for(const root of roots) {
  if(!walk(load(root),[root],root)) skipped.push(root)
}
// These roots depend on runtime callbacks or have no declared arguments.
// Keep a small reviewed offline baseline instead of evaluating the callback.
const fallback={
 composer:['install','update','require','remove','dump-autoload','show','validate','run-script'],
 'create-video':['--help'], drush:['status','cache:rebuild','help','list'],
 kamal:['deploy','setup','app','config','version'], magento:['list','help','cache:clean','cache:flush','setup:upgrade'],
 mask:['--help','--version'],php:['-v','-h','-l','-m','-i','-r','-S','-f'],
 rails:['server','console','test','routes','generate','db:migrate'],speedtest:['--help','--version','--format','--server-id'],
 task:['--list','--help','--version'],z:['-l','-r','-t']
}
for(const [root,items] of Object.entries(fallback)){
 const row=rows.get(root)
 const subs=items.filter(n=>!n.startsWith('-'))
 if(subs.length) {
    row.children=subs.map(n=>[[n],''])
    for(const n of subs) rows.set(root+' '+n,{})
 } else row.options=items.map(name=>intern({names:[name]}))
 if(root==='php'||root==='mask')row.args=[{name:'file',kind:'path'}]
 row.supplement=true
}
// Avoid duplicate descriptions between parent menus and leaf commands.
for(const [key,row] of rows) if (key.includes(' ')) delete row.desc
writeFileSync(output+'options.jsonl',[...optionIds.keys()].join('\n')+'\n')
const lines=[...rows.keys()].sort().map(k=>k+'\t'+JSON.stringify(rows.get(k))+'\n').join('')
writeFileSync(output+'commands.tsv',lines)
const dataOnly=[...rows.keys()].filter(k=>!k.includes(' ')&&!rows.get(k).args&&!rows.get(k).children&&!rows.get(k).options)
const report={dataOnly,supplemented:Object.keys(fallback),version,sha512,upstreamRoots:roots.length,convertedRoots:roots.length-skipped.length,contexts:rows.size,
  skipped,withDynamicFields:[...dynamic].sort(),versions}
writeFileSync(output+'coverage.json',JSON.stringify(report,null,2)+'\n')
console.log('Root specs',report.convertedRoots,'of',roots.length,'contexts',rows.size,'skipped',skipped)
