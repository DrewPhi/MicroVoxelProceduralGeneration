// MP4 and model sheet capture for ./eval visual.
// Stream one exact replay frame at a time. No wall-clock screen recording.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import { existsSync } from 'node:fs';
import { mkdtemp, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { stageGallery, stageWalking } from './gallery.mjs';

const output=resolve(process.argv[2]);
const mode=process.argv[4],turntable=mode==='turntable';
const live=mode==='play';
const nativeGL=process.env.CREATURE_NATIVE_GL==='1';
const species=turntable?'models-'+process.argv[3]:process.argv[3]+(mode==='recovery'?'-recovery':'');

// Only include captures from ./eval. Interpolate numeric seeds and counts,
// never imported model names, captions, or arbitrary filenames.
async function expeditionStills(root){
    const folders=(await readdir(root)).filter(d=>/^expedition-earth-\d{1,10}$/.test(d));
    const items=[];
    for(const dir of folders.sort((a,b)=>a.localeCompare(b,'en',{numeric:true}))){
        const number=Number(dir.slice('expedition-earth-'.length));
        const file=join(root,dir,'report.json');
        if(!existsSync(file)||!existsSync(join(root,dir,'expedition.png')))continue;
        const report=JSON.parse(await readFile(file,'utf8'));
        if(report.seed!==number||!report.wildlife?.territories?.length)continue;
        const labels=[];
        for(const [key,plural] of Object.entries({deer:'deer',fox:'foxes',meerkat:'meerkats',spider:'spiders',conure:'conures',koi:'koi'})){
            const points=report[key+'_positions'];
            if(Array.isArray(points)&&points.length)labels.push(points.length+' '+(points.length===1?key:plural));
        }
        const image=dir+'/expedition.png';
        const movie=existsSync(join(root,dir,'expedition.mp4'));
        const media=movie
            ?'<video preload="metadata" muted playsinline loop controls poster="'+image+'" src="'+dir+'/expedition.mp4" aria-label="Expedition seed '+number+'"></video>'
            :'<a href="'+image+'"><img alt="Expedition seed '+number+'" src="'+image+'"></a>';
        items.push('<figure>'+media+'<a href="'+image+'">Seed '+number+' ↗</a><small>'+labels.join(' · ')+'</small></figure>');
        if(items.length===12)break;
    }
    if(!items.length)return '';
    return '<aside id="encounters"><h2>Expedition sightings</h2><p>Counts include all active animals nearby. Open a still to see it at full size. To visit a location, use its seed in the launch command.</p>'
        +'<code>./tools/play_earth.sh expedition --seed 68</code><div id="habitats">'+items.join('')+'</div></aside>';
}
const profile=await mkdtemp(join(tmpdir(),'frontier-creature-'));
const tempFilm=join(output,species+'.partial.mp4');
const chrome=spawn(process.env.CHROME || 'google-chrome',[
    ...(live?[]:['--headless=new']),'--no-first-run','--no-default-browser-check',
    '--disable-background-networking','--disable-extensions','--disable-sync',
    '--disable-component-update','--disk-cache-size=1048576','--disable-default-apps',
    ...(live?[]:nativeGL?['--use-gl=angle','--use-angle=gl']:
        ['--use-gl=angle','--use-angle=swiftshader','--enable-unsafe-swiftshader']),
    '--user-data-dir='+profile,'--remote-debugging-pipe','about:blank'
],{stdio:['ignore','ignore','pipe','pipe','pipe']});
let pending=new Map(),id=0,buf='',log='',encoder,simulation,closed=false,liveStarted=false;
for(const signal of ['SIGTERM','SIGINT']){
    process.once(signal,()=>{
        if(live)closed=true;
        fail(Error('Interrupted by '+signal));
        chrome.kill();
        encoder?.kill();
        simulation?.kill();
    });
}
chrome.stderr.on('data',b=>{log=(log+b).slice(-2500)});
function fail(error){
    for(const item of pending.values())item.reject(error);
    pending.clear();
}
chrome.on('error',fail);
const closing=new Promise(done=>chrome.once('close',()=>{
    closed=true;
    fail(Error('Chrome stopped. '+log));done();
}));
chrome.stdio[3].on('error',fail);
chrome.stdio[4].setEncoding('utf8').on('data',s=>{
    buf+=s;
    while(buf.includes('\0')){
        const i=buf.indexOf('\0'),r=JSON.parse(buf.slice(0,i));buf=buf.slice(i+1);
        const p=pending.get(r.id);
        if(p){pending.delete(r.id);r.error?p.reject(Error(r.error.message)):p.resolve(r.result)}
    }
});
function send(method,params={},sessionId){
    if(closed)return Promise.reject(Error('Browser closed'));
    return new Promise((resolve,reject)=>{
        const mid=++id;
        const timer=setTimeout(()=>{pending.delete(mid);reject(Error(method+' timed out. '+log))},30000);
        pending.set(mid,{resolve:x=>{clearTimeout(timer);resolve(x)},reject:x=>{clearTimeout(timer);reject(x)}});
        chrome.stdio[3].write(JSON.stringify({id:mid,method,params,sessionId})+'\0');
    });
}
try{
    const tab=live&&(await send('Target.getTargets')).targetInfos.find(t=>t.type==='page');
    const {targetId}=tab||await send('Target.createTarget',{url:'about:blank'});
    const {sessionId}=await send('Target.attachToTarget',{targetId,flatten:true});
    async function evaluate(expression){
        const r=await send('Runtime.evaluate',{expression,returnByValue:true},sessionId);
        if(r.exceptionDetails)throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
        return r.result.value;
    }
    async function waitFor(condition){
        for(let i=0;i<100;i++){
            await sleep(100);
            if(await evaluate(condition))return;
        }
        throw Error('Viewer did not reach '+condition);
    }
    async function openViewer(folder){
        const url=pathToFileURL(join(folder,mode==='herd'?'herd.html':'index.html')).href+'?record';
        await send('Page.navigate',{url},sessionId);
        await waitFor('location.href==='+JSON.stringify(url)+' && !!(window.lengths || document.querySelector("#err")?.textContent)');
        const err=await evaluate("document.querySelector('#err')?.textContent");
        if(err)throw Error(err);
        if(nativeGL)console.log('WebGL device',await evaluate("gl.getParameter(gl.getExtension('WEBGL_debug_renderer_info')?.UNMASKED_RENDERER_WEBGL||gl.RENDERER)"));
        return evaluate('window.lengths');
    }
    const views=['side','quarter','above'];
    async function captureModels(folder){
        for(const [index,label] of views.entries()){
            const jpg=await evaluate('recordModel('+index+')');
            await writeFile(join(folder,label+'.jpg'),Buffer.from(jpg,'base64'));
        }
    }
    const lengths=turntable?null:await openViewer(output);
    const frame=async(i,n,rig=false)=>Buffer.from(await evaluate('recordFrame('+[i,n,rig]+')'),'base64');
    if(mode==='herd'){
        const jpeg=Buffer.from(await evaluate('recordHerd()'),'base64');
        await writeFile(join(output,'herd.jpg'),jpeg);
        console.log('Saved herd.jpg');
    }else if(!turntable&&!live){
        const stills=lengths.length===11?[37,38,33,31,68,29,34,25,23,28,48]:
            lengths.map(n=>Math.floor(n*.42));
        for(const [i,n] of stills.entries())
            await writeFile(join(output,'case-'+(i+1)+'.jpg'),await frame(i,n));
        const inspect=Math.min(2,lengths.length-1);
        await writeFile(join(output,'skeleton.jpg'),await frame(inspect,Math.min(35,lengths[inspect]-1),true));
        if(lengths.length===11)await writeFile(join(output,'impact.jpg'),await frame(10,42));
        else for(const [i,n] of lengths.entries())for(const [position,k] of [['start',0],['end',n-1]])
            await writeFile(join(output,'case-'+(i+1)+'-'+position+'.jpg'),await frame(i,k));
        await captureModels(output);
        console.log('Preview frames ready.');
    }
    if(mode==='stills'){
        const controls=await evaluate(`(()=>{
            presets[2].click();
            $('#rig').click();
            if(playing || standing!==2 || !skeleton || !presets[2].matches('[aria-pressed=true]'))return false;
            $('#rig').click();
            tabs[0].click();
            return playing && standing===-1 && !skeleton && !$('#err').textContent;
        })()`);
        if(!controls)throw Error('Could not switch between the standing rig and motion');
    }
    if(mode==='film'||turntable||mode==='recovery'){
        const fps=turntable?60:30;
        encoder=spawn('ffmpeg',['-v','error','-y','-f','image2pipe','-framerate',String(fps),'-vcodec','mjpeg',
            '-i','pipe:0','-c:v','libx264','-threads','4','-preset','veryfast','-crf','16','-pix_fmt','yuv420p',
            '-maxrate','5M','-bufsize','6M','-movflags','+faststart',tempFilm],{stdio:['pipe','ignore','inherit']});
        const finished=once(encoder,'close');
        async function writeFrame(jpeg){
            if(!encoder.stdin.write(jpeg))await once(encoder.stdin,'drain');
        }
        if(turntable){
            const count=7*fps;
            for(const name of process.argv.slice(5)){
                const dir=join(output,name+'-'+process.argv[3]);
                await openViewer(dir);
                await captureModels(dir);
                for(let i=0;i<count;i++){
                    const jpeg=Buffer.from(await evaluate('recordTurn('+i+','+count+')'),'base64');
                    if(i===0)await writeFile(join(dir,'turntable.jpg'),jpeg);
                    await writeFrame(jpeg);
                }
                console.log('Recorded orbit',name);
            }
        }else{
            for(const [i,n] of lengths.entries()){
                if((i>=8)!==(mode==='recovery'))continue;
                for(let f=0;f<n;f++)await writeFrame(await frame(i,f,i===7));
                console.log('Recorded case',i+1,'of',lengths.length);
            }
        }
        encoder.stdin.end();
        const [code]=await finished;
        if(code!==0)throw Error('FFmpeg exited with code '+code);
        if(!turntable){
            const samples=[];
            let frames=0;
            for(const [i,n] of lengths.entries()){
                if((i>=8)!==(mode==='recovery'))continue;
                samples.push((frames+Math.floor(n/2))/fps);
                frames+=n;
            }
            await evaluate("window.decodeTest=document.createElement('video');decodeTest.muted=true;decodeTest.src="+JSON.stringify(pathToFileURL(tempFilm).href));
            await waitFor('decodeTest.videoWidth===960 && decodeTest.videoHeight===540 && Math.abs(decodeTest.duration-'+frames/fps+')<0.02');
            for(const t of samples){
                await evaluate('decodeTest.currentTime='+t);
                await waitFor('!decodeTest.seeking && decodeTest.readyState>=2 && Math.abs(decodeTest.currentTime-'+t+')<0.04');
            }
            console.log('Verified',samples.length,'chapters in',species+'.mp4',frames/fps,'seconds');
        }
        await rename(tempFilm,join(output,species+'.mp4'));
    }
    if(live||(mode==='stills'&&['humanoid','conure','koi','custom','kingfisher','trout'].includes(species))){
        await evaluate('startLive()');
        simulation=spawn('target/release/creature_lab',[output,String(await evaluate('study.seed')),species,'play'],
            {stdio:['pipe','pipe','inherit']});
        const lines=createInterface({input:simulation.stdout})[Symbol.asyncIterator]();
        async function tick(ticks,keys){
            simulation.stdin.write(JSON.stringify([ticks,...keys])+'\n');
            const {done,value}=await lines.next();
            if(done)throw Error('Native simulation stopped');
            return JSON.parse(value);
        }
        if(live){
            await tick(0,await evaluate('readDrive()'));
            liveStarted=true;
            console.log(await evaluate("document.querySelector('main>small').textContent"),'· Escape exit');
            let last=performance.now(),credit=0;
            while(!closed){
                const keys=await evaluate('readDrive()');
                if(!keys)break;
                const now=performance.now();
                credit+=Math.min(100,now-last)*.24;
                last=now;
                const ticks=Math.floor(credit);
                credit-=ticks;
                const state=await tick(ticks,keys);
                await evaluate('drawLive('+JSON.stringify(state)+')');
                await sleep(Math.max(0,16-(performance.now()-now)));
            }
        }else{
            const key=(code,action)=>evaluate("dispatchEvent(new KeyboardEvent('"+action+"',{code:'"+code+"'}))");
            const press=code=>key(code,'keydown');
            const release=code=>key(code,'keyup');
            async function advance(count){
                let frame;
                for(let i=0;i<count;i++)frame=await tick(24,await evaluate('readDrive()'));
                await evaluate('drawLive('+JSON.stringify(frame)+')');
                return frame;
            }
            if(species==='custom'){
                const count=await evaluate('study.parts.length');
                const start=await advance(2);
                if(start[0].length!==count)throw Error('Model and simulation disagree');
                if(await evaluate("study.kind==='custom'")){
                    await press('KeyC');
                    const cut=await advance(2);
                    if(!(cut[6]>=1&&cut[6]<count)||cut[0].length!==count)
                        throw Error('Invalid limb release on custom walker');
                    await press('KeyR');
                    if((await advance(1))[6]!==null)throw Error('Custom rig reset failed');
                }
                console.log('Live custom rig verified.');
            }else if(species==='conure'||species==='kingfisher'){
                const start=await tick(0,await evaluate('readDrive()'));
                await press('KeyW');await press('Space');await press('KeyA');
                const up=await advance(12);
                if(up[0][0][1]<start[0][0][1]+6||up[4]<.6)throw Error('Conure failed to climb or turn '+up[0][0]);
                await release('Space');await release('KeyA');await press('KeyG');
                if((await advance(2))[3]!=='Glide')throw Error('Glide failed');
                await release('KeyW');await press('KeyL');
                const ground=await advance(38);
                if(ground[3]!=='Perched')throw Error('Landing failed '+ground[3]+' '+ground[0][0]);
                await press('KeyR');
                if((await tick(0,await evaluate('readDrive()')))[0][0][0]!==0)throw Error('Reset failed');
                console.log('Live takeoff, turn, glide, landing and reset verified.');
            }else if(species==='koi'||species==='trout'){
                const start=await tick(0,await evaluate('readDrive()'));
                await press('KeyW');await press('ShiftLeft');
                const down=await advance(15);
                if(down[0][0][1]>start[0][0][1]-2||down[0][0][0]<4)throw Error('Dive failed '+down[0][0]);
                await release('ShiftLeft');await press('Space');await press('KeyA');
                const up=await advance(22);
                if(up[0][0][1]<down[0][0][1]+3||up[4]<1.)throw Error('Rise or turn failed '+up[0][0]);
                await press('KeyG');
                if((await advance(1))[3]!=='Gliding')throw Error('Coasting failed');
                await press('KeyR');
                if((await tick(0,await evaluate('readDrive()')))[0][0][0]!==0)throw Error('Reset failed');
                console.log('Live swimming, diving, rising, turning, coasting and reset verified.');
            }else{
            await press('KeyW');
            let state;
            for(let i=0;i<22;i++)state=await tick(24,await evaluate('readDrive()'));
            if(!(state[0][0][0]>23&&state[0][0][1]>10))throw Error('Player failed to walk over the ridge '+state[0][0]);
            await evaluate('drawLive('+JSON.stringify(state)+')');
            await release('KeyW');
            await press('KeyK');
            state=await tick(24,await evaluate('readDrive()'));
            if(state[5]||state[3]!=='Lateral impact')throw Error('Player missed knockdown');
            await press('KeyR');
            state=await tick(0,await evaluate('readDrive()'));
            if(!state[5]||state[0][0][0]!==0)throw Error('Player failed to reset');
            await press('KeyA');
            for(let i=0;i<8;i++)state=await tick(24,await evaluate('readDrive()'));
            if(!(state[4]>0.8))throw Error('Player failed to turn');
            await release('KeyA');
            await press('KeyM');
            state=await tick(24,await evaluate('readDrive()'));
            if(state[5])throw Error('Motors failed to turn off');
            await press('KeyR');
            for(let i=0;i<6;i++)state=await tick(24,await evaluate('readDrive()'));
            await press('KeyP');
            state=await tick(24,await evaluate('readDrive()'));
            if(!state[5]||state[2]<0.2)throw Error('Strong push must leave motors on');
            if(await evaluate('study.seed===68')){
                let righting=false;
                for(let i=0;i<75;i++){
                    state=await tick(24,await evaluate('readDrive()'));
                    righting||=state[3]==='Righting';
                }
                if(!righting||state[0][0][1]<13||state[2]>.32)throw Error('Player did not get up from a push');
            }
            await press('KeyR');await press('KeyW');
            await advance(6);await press('KeyX');
            const limp=await advance(2);
            if(limp[3]!=='Passive joints'||limp[5]||limp[0].length!==15)throw Error('Failed to release motors');
            if(await evaluate('study.seed===68')){
                let gathered=false;
                for(let i=0;i<85;i++){
                    state=await advance(1);
                    gathered||=state[3]==='Gathering';
                }
                if(!gathered||!state[5]||state[0][0][1]<13||state[2]<.1||state[3]!=='')
                    throw Error('Active recovery did not return to walking '+JSON.stringify(state.slice(2)));
            }
            await press('KeyM'); await press('KeyX');
            const off=await advance(12);
            if(off[5]||off[3]!=='Passive joints')throw Error('Unpowered ragdoll tried to stand');
            await press('KeyC');
            const cut=await advance(5);
            if(cut[6]!==9||cut[0].length!==15)throw Error('Released parts must stay simulated');
            await press('KeyR');
            const fresh=await advance(1);
            if(fresh[6]!==null||!fresh[5])throw Error('Reset must restore joints');
            console.log('Live movement, turning, impact, motors, ragdoll, separation and reset verified.');
            }
        }
    }
    // A turntable refreshes all four portraits at the selected seed.
    // Individual --stills runs can reuse the other species' local images.
    const seed=await evaluate('study.seed');
    const root=turntable?output:resolve(output,'..');
    const cast=['fox','deer','spider','meerkat'];
    if(((mode==='stills'&&cast.includes(species))||turntable) && cast.every(name=>views.every(
        view=>existsSync(join(root,name+'-'+seed,view+'.jpg'))))){
        await send('Emulation.setDeviceMetricsOverride',{width:1232,height:800,deviceScaleFactor:1,mobile:false},sessionId);
        const models=pathToFileURL(resolve('creatures/models.html')).href+'?seed='+seed;
        await send('Page.navigate',{url:models},sessionId);
        await waitFor('document.querySelector("#sheet")?.dataset.ready==="quarter"');
        if(existsSync(join(root,'models-'+seed+'.mp4'))){
            await waitFor('!orbit.hidden && video.videoWidth===960 && video.videoHeight===540 && Math.abs(video.duration-28)<0.02');
            for(const t of [2,9,16,23]){
                await evaluate('video.currentTime='+t);
                await waitFor('!video.seeking && video.readyState>=2 && Math.abs(video.currentTime-'+t+')<0.02');
            }
            console.log('All four studio orbits decoded.');
        }
        for(const view of views){
            await evaluate('document.querySelector("[data-view='+view+']").click()');
            await waitFor('document.querySelector("#sheet").dataset.ready==="'+view+'"');
            const count=await evaluate('document.images.length');
            const baseline=cast.every(name=>existsSync(join(root,name+'-'+seed,'before',view+'.jpg')));
            if(count!==(baseline?8:4))throw Error('Incomplete model sheet for '+view);
            const {cssContentSize}=await send('Page.getLayoutMetrics',{},sessionId);
            const clip={...cssContentSize,scale:1};
            const image=await send('Page.captureScreenshot',{format:'jpeg',quality:94,captureBeyondViewport:true,clip},sessionId);
            const still=join(root,'models-'+seed+(view==='quarter'?'':'-'+view)+'.jpg');
            await writeFile(still,Buffer.from(image.data,'base64'));
            console.log('Model sheet verified',still);
        }
    }
    // Verify the local comparison pages when their videos exist. Check
    // decoded frames at every chapter and capture one synchronized frame.
    const walkSite=process.env.CREATURE_GALLERY==='1'&&mode==='stills'&&species==='humanoid'
        ?await stageWalking(root,seed,[...cast,'humanoid']):null;
    async function compare(names,section,suffix,offsets,duration){
        if(!names.every(name=>existsSync(join(root,name+'-'+seed,name+suffix+'.mp4'))))return;
        await send('Emulation.setDeviceMetricsOverride',{width:1440,height:1040,deviceScaleFactor:1,mobile:false},sessionId);
        const watch=pathToFileURL(walkSite||resolve('creatures/watch.html')).href+'?seed='+seed+'&'+section;
        await send('Page.navigate',{url:watch},sessionId);
        await waitFor('location.href==='+JSON.stringify(watch)+' && typeof ready==="function" && ready().length==='+names.length+' && time()>0.05');
        await evaluate('pause()');
        await waitFor('videos.length==='+names.length+' && videos.every(v=>v.videoWidth===960 && v.videoHeight===540 && Math.abs(v.duration-'+duration+')<0.02)');
        for(const t of offsets){
            await evaluate('jump('+t+')');
            await waitFor('videos.every(v=>!v.seeking && v.readyState>=2 && Math.abs(v.currentTime-'+t+')<0.04)');
        }
        if(section==='recovery'){
            if(walkSite)await waitFor('document.querySelector(".lineup img").naturalWidth>0');
            const focus=await evaluate('(()=>{focusOn(tiles[4]);const yes=tiles[0].hidden&&!tiles[4].hidden;focusOn(tiles[4]);return yes&&!tiles[0].hidden})()');
            if(!focus)throw Error('Could not enlarge and restore the fifth rig');
        }
        const image=await send('Page.captureScreenshot',{format:'jpeg',quality:93},sessionId);
        const still=join(root,section+'-'+seed+'.jpg');
        await writeFile(still,Buffer.from(image.data,'base64'));
        console.log('Comparison player verified',still);
    }
    if(mode==='stills'){
        const duration=lengths.slice(0,8).reduce((a,b)=>a+b,0)/30;
        if(species==='humanoid'){
            if(walkSite)await compare(cast,'creatures','',[1.2,4.5,12,17,20.8,23.1,26.5,7.9],duration);
            await compare(['humanoid'],'player','',[1,5,9,12,17,21,24,26.5,4.4],duration);
            await compare([...cast,'humanoid'],'recovery','-recovery',[.3,4.8,5.2,9.8,15.7,11.4],16);
        }else if(cast.includes(species))await compare(cast,'creatures','',[1.2,4.5,12,17,20.8,23.1,26.5,7.9],duration);
    }
    if(mode==='stills'&&species==='ecosystem'){
        const earth=['nature','hunt','flock','school','herd','expedition'];
        if(existsSync(join(output,'ecosystem.mp4')) && earth.every(k=>existsSync(join(root,k+'-earth',k+'.mp4')))){
            // Count projected centres with the actual camera. This catches
            // a flock flying behind the lens. Terrain can still occlude it.
            for(const key of earth){
                const directory=join(root,key+'-earth');
                const read=async name=>JSON.parse(await readFile(join(directory,name+'.json'),'utf8'));
                const [camera,report]=await Promise.all([read(key+'.capture'),read('report')]);
                const m=camera.eye_relative_view_projection_columns;
                const framed=p=>{
                    const [x,y,z]=p.map((v,i)=>v-camera.eye[i]);
                    const row=i=>m[i]*x+m[i+4]*y+m[i+8]*z+m[i+12];
                    const w=row(3);
                    return w>0 && Math.abs(row(0))<w && Math.abs(row(1))<w && row(2)>=0 && row(2)<=w;
                };
                const points=['conure','deer','koi','fox','meerkat','spider'].flatMap(k=>report[k+'_positions']||[]);
                const n=points.filter(framed).length;
                console.log('Creature study',key,'has',n,'of',points.length,'actor centres in the final frustum');
                if(!n && key!=='expedition')throw Error('All animals left the final frame of '+key);
            }
            // Save a normal local file as well, so opening it doesn't depend
            // on preserving a query string in the OS file manager.
            const page=join(root,'wildlife-'+seed+'.html');
            const sightings=await expeditionStills(root);
            const html=(await readFile('creatures/physics.html','utf8'))
                .replace('<!-- local expedition stills -->',()=>sightings)
                .replace('<html lang="en">','<html lang="en" data-wildlife="'+Number(seed)+'">')
                .replaceAll('../output/engine/eval/','./').replaceAll('watch.html','../../../creatures/watch.html');
            await writeFile(page,html);
            const gallery=pathToFileURL(page).href;
            await send('Emulation.setDeviceMetricsOverride',{width:1376,height:930,deviceScaleFactor:1,mobile:false},sessionId);
            await send('Page.navigate',{url:gallery},sessionId);
            await waitFor('location.href.split("#")[0]==='+JSON.stringify(gallery)+' && document.querySelectorAll("nav button").length===7');
            for(const key of [...earth,'ecosystem']){
                await evaluate('buttons[entries.findIndex(e=>e[0]==='+JSON.stringify(key)+')].click()');
                await waitFor("film.currentSrc.endsWith('/"+key+".mp4') && film.readyState>=2 && film.videoWidth===960 && film.videoHeight===540");
                await evaluate('film.pause();film.currentTime=1.4');
                await waitFor('!film.seeking && film.readyState>=2 && Math.abs(film.currentTime-1.4)<0.04');
            }
            await waitFor('Array.from(document.querySelectorAll("nav img,#habitats img")).every(i=>i.complete && i.naturalWidth>0)');
            await waitFor('Array.from(document.querySelectorAll("#habitats video")).every(v=>v.readyState>=1 && Math.abs(v.duration-6)<.04 && v.videoWidth===960)');
            await evaluate('document.querySelectorAll("#habitats video").forEach(v=>{v.currentTime=.6})');
            await waitFor('Array.from(document.querySelectorAll("#habitats video")).every(v=>!v.seeking && v.readyState>=2 && Math.abs(v.currentTime-.6)<.04)');
            console.log('Verified',await evaluate('document.querySelectorAll("#habitats figure").length'),'expedition sightings with',await evaluate('document.querySelectorAll("#habitats video").length'),'seeded films');
            const still=await send('Page.captureScreenshot',{format:'jpeg',quality:94},sessionId);
            await writeFile(join(root,'wildlife-'+seed+'.jpg'),Buffer.from(still.data,'base64'));
            await send('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true},sessionId);
            if(!await evaluate('document.documentElement.scrollWidth<=innerWidth'))throw Error('Mobile wildlife player overflow');
            console.log('Verified wildlife reel, six native Earth films, seeking and mobile layout.');
        }
    }
    if(mode==='stills'&&species==='conure'){
        const all=['conure','climber','koi','shore','crossing','burrow','pack','injury','collision','beetle','kingfisher','trout'];
        if(process.env.CREATURE_GALLERY==='1'&&!all.every(n=>existsSync(join(root,n+'-'+seed,n+'.mp4'))))
            throw Error('Record all motion studies before staging the gallery.');
        if(all.every(n=>existsSync(join(root,n+'-'+seed,n+'.mp4')))){
            await send('Emulation.setDeviceMetricsOverride',{width:1376,height:930,deviceScaleFactor:1,mobile:false},sessionId);
            // A staged GitHub Pages export uses the same player and fixed-seed media.
            const site=process.env.CREATURE_GALLERY==='1'?await stageGallery(root,seed,all):null;
            const gallery=pathToFileURL(site||resolve('creatures/physics.html')).href+'?seed='+seed;
            await send('Page.navigate',{url:gallery},sessionId);
            await waitFor('location.href.split("#")[0]==='+JSON.stringify(gallery)+' && document.querySelectorAll("nav button").length==='+all.length);
            for(const name of [...all.slice(1),'conure']){
                await evaluate('buttons[entries.findIndex(e=>e[0]==='+JSON.stringify(name)+')].click()');
                await waitFor("film.currentSrc && new URL(film.currentSrc).pathname.endsWith('/"+name+".mp4') && film.readyState>=2 && film.videoWidth===960 && film.videoHeight===540");
                if(site){
                    const time=await evaluate("document.querySelector('#chapters button:last-child').click();release.chapters['"+name+"'].at(-1).start/30");
                    await waitFor('!film.seeking && film.readyState>=2 && film.currentTime>='+time+'-.04 && film.currentTime<'+time+'+1');
                }
                await evaluate('film.pause();film.currentTime=1.4');
                await waitFor('!film.seeking && film.readyState>=2 && Math.abs(film.currentTime-1.4)<0.04');
            }
            await waitFor('Array.from(document.images).every(i=>i.complete && i.naturalWidth>0)');
            if(site){
                await waitFor("['earth','dunes','wildlife','foxes','ocean'].every(id=>!document.getElementById(id).hidden)");
                for(const [key,chapter] of [['climber',6],['burrow',2],['beetle',2],['shore',2],['crossing',3]]){
                    await evaluate(`location.hash="#${key}/${chapter}"`);
                    await waitFor(`film.currentSrc && new URL(film.currentSrc).pathname.endsWith('/${key}.mp4') && film.readyState>=2 && !film.seeking && Math.abs(film.currentTime-release.chapters['${key}'][${chapter-1}].start/30)<1`);
                }
                for(const key of ['burrow','beetle','trout','kingfisher']){
                    await evaluate(`location.hash="#${key}/earth"`);
                    await waitFor(`film.currentSrc.includes('/${key}-earth/') && film.readyState>=2 && film.videoWidth===960 && film.videoHeight===540 && Math.abs(film.duration-${key==='burrow'?24:6})<.04 && document.getElementById("chapters").hidden`);
                    if(key!=='burrow'){
                        const available=await evaluate(`!document.getElementById('model').hidden && document.getElementById('model').href.endsWith('/${key}.json')`);
                        if(!available||!existsSync(join(root,'creature-gallery-'+seed,key+'.json')))
                            throw Error('Missing model download for '+key);
                    }
                    await evaluate('document.getElementById("game").click()');
                    await waitFor(`film.currentSrc.includes('/${key}-${seed}/') && film.readyState>=2 && !document.getElementById("chapters").hidden`);
                }
                await evaluate('location.hash="#conure"');
                await waitFor('film.currentSrc && new URL(film.currentSrc).pathname.endsWith("/conure.mp4") && film.readyState>=2');
                await evaluate('film.pause();film.currentTime=1.4');
                await waitFor('!film.seeking && film.readyState>=2 && Math.abs(film.currentTime-1.4)<0.04');
            }
            const still=await send('Page.captureScreenshot',{format:'jpeg',quality:94},sessionId);
            await writeFile(join(root,'physics-'+seed+'.jpg'),Buffer.from(still.data,'base64'));
            await send('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true},sessionId);
            if(!await evaluate('document.documentElement.scrollWidth<=innerWidth'))throw Error('Mobile motion player overflow');
            console.log('Physics gallery verified, '+all.length+' motion studies'+(site?', four Earth recordings':'')+' and mobile layout.');
        }
    }
}catch(error){
    if(!liveStarted||!(closed||/Target closed|Session closed|No session with given id/.test(error.message)))throw error;
}finally{
    simulation?.kill();
    encoder?.kill();
    chrome.kill();
    await closing;
    await rm(profile,{recursive:true,force:true,maxRetries:3});
    if(encoder)await rm(tempFilm,{force:true});
}
