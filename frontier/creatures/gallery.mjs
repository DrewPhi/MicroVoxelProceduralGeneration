// Optional static export inside ./eval visual. Only copy player media,
// with chapter boundaries derived from the recorded 30 Hz pose streams.
import {copyFile, mkdir, readFile, writeFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';

export async function stageGallery(root, seed, studies) {
    const site=join(root,'creature-gallery-'+seed);
    const chapters={}, versions={};
    async function stage(dir, files) {
        await mkdir(join(site,dir),{recursive:true});
        for(const name of files)await copyFile(join(root,dir,name),join(site,dir,name));
    }
    for(const key of studies) {
        const dir=key+'-'+seed;
        const text=await readFile(join(root,dir,'index.html'),'utf8');
        const start=text.indexOf('const study=');
        if(start<0)throw Error('Missing playback data for '+key);
        const {cases}=JSON.parse(text.slice(start+'const study='.length,text.indexOf(';\n',start)));
        let frames=0;
        chapters[key]=cases.map(c=>{
            const chapter={title:c.title,start:frames};
            frames+=c.frames.length;
            return chapter;
        });
        if(key==='crossing'){
            // Use measured contact changes to seek within one continuous take.
            const cues=cases[0].frames.map(frame=>frame[3]);
            const swim=cues.indexOf('Treading water');
            const climb=cues.indexOf('Climbing out',cues.lastIndexOf('Treading water')+1);
            if(swim<=0||climb<=swim||cues.lastIndexOf('Across')<=climb)
                throw Error('The humanoid did not complete the channel crossing.');
            chapters[key]=[{title:'Approach',start:0},{title:'Deep water',start:swim},{title:'Far bank',start:climb}];
        }
        const thumb={conure:2,climber:2,shore:'1-end',injury:'2-end',pack:2}[key]||1;
        await stage(dir,['index.html',key+'.mp4','case-'+thumb+'.jpg']);
        // Replacing a film under its existing name can leave a returning viewer
        // with the old, shorter video and no way to seek to the new chapters.
        versions[key]=createHash('sha256').update(await readFile(join(site,dir,key+'.mp4'))).digest('hex').slice(0,12);
    }
    for(const [actor,view] of [['conure','flowers'],['fox','companions'],['koi','koi'],['wildlife','wildlife'],['pack','pack'],['burrow','burrow'],['beetle','beetle'],['kingfisher','kingfisher'],['trout','trout']]) {
        await stage(actor+'-earth',[view+'.png']);
    }
    for(const actor of ['beetle','burrow','kingfisher','trout']) {
        const dir=actor+'-earth', file=actor+'.mp4';
        await stage(dir,[file]);
        versions[dir]=createHash('sha256').update(await readFile(join(site,dir,file))).digest('hex').slice(0,12);
    }
    for(const key of ['beetle','kingfisher','trout'])
        await copyFile('creatures/examples/'+key+'.json',join(site,key+'.json'));
    const release=JSON.stringify({seed,chapters,versions}).replaceAll('<','\\u003c');
    const html=(await readFile('creatures/physics.html','utf8'))
        .replace('const release=null;',()=> 'const release='+release+';')
        .replaceAll('../output/engine/eval/','')
        .replace('<strong>MICROVOXEL</strong>','<a href="../../"><strong>MICROVOXEL</strong></a>')
        .replace('href="watch.html"','href="../"')
        .replace('<title>','<link rel="icon" href="../../mark.svg">\n<meta name="description" content="Procedural creature motion in MicroVoxel. Watch a jewel beetle reroute around a wall, a sun conure take flight and a meerkat dig a tunnel. Orbit the voxel scenes in 3D.">\n<title>')
        .replace('#ffda64','#faff75').replace('#cfbbfa','#c3a5ff').replace('#16141d','#222323');
    const index=join(site,'index.html');
    await writeFile(index,html);
    return index;
}

// Keep the published walking comparisons on the same player as ./eval.
// Flat filenames preserve links to the original animal films.
export async function stageWalking(root, seed, names) {
    const site=join(root,'creature-walk-'+seed);
    const versions={};
    await mkdir(site,{recursive:true});
    for(const name of names){
        const folder=join(root,name+'-'+seed);
        const copy=(src,dst)=>copyFile(join(folder,src),join(site,dst));
        await copy('index.html',name+'.html');
        await copy('case-1.jpg',name+'.jpg');
        for(const suffix of ['','-recovery']){
            const clip=name+suffix+'.mp4';
            await copy(clip,clip);
            versions[clip]=createHash('sha256').update(await readFile(join(site,clip))).digest('hex').slice(0,12);
        }
    }
    await copyFile(join(root,'deer-'+seed,'herd.jpg'),join(site,'herd.jpg'));
    await copyFile(join(root,'models-'+seed+'.mp4'),join(site,'models.mp4'));
    const release=JSON.stringify({seed,versions});
    const html=(await readFile('creatures/watch.html','utf8'))
        .replace('const release=null;',()=> 'const release='+release+';')
        .replace('<strong>MICROVOXEL</strong>','<a href="../"><strong>MICROVOXEL</strong></a>')
        .replace('<title>','<link rel="icon" href="../mark.svg"><meta name="description" content="Compare five procedural voxel bodies walking, falling and getting back up. Step through the same movement one frame at a time.">\n<meta property="og:image" content="https://drewphi.github.io/microvoxel-gallery/creatures/fox.jpg">\n<title>')
        .replace('#ffda64','#faff75').replace('#d2b9ff','#c3a5ff').replace('#15131c','#222323');
    const index=join(site,'index.html');
    await writeFile(index,html);
    return index;
}
