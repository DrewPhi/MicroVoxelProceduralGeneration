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
        const thumb={conure:2,climber:2,shore:'1-end',injury:'2-end',pack:2}[key]||1;
        await stage(dir,['index.html',key+'.mp4','case-'+thumb+'.jpg']);
        // Replacing a film under its existing name can leave a returning viewer
        // with the old, shorter video and no way to seek to the new chapters.
        versions[key]=createHash('sha256').update(await readFile(join(site,dir,key+'.mp4'))).digest('hex').slice(0,12);
    }
    for(const [actor,view] of [['conure','flowers'],['fox','companions'],['koi','koi'],['wildlife','wildlife'],['pack','pack']]) {
        await stage(actor+'-earth',[view+'.png']);
    }
    const release=JSON.stringify({seed,chapters,versions}).replaceAll('<','\\u003c');
    const html=(await readFile('creatures/physics.html','utf8'))
        .replace('const release=null;',()=> 'const release='+release+';')
        .replaceAll('../output/engine/eval/','')
        .replace('<strong>MICROVOXEL</strong>','<a href="../../"><strong>MICROVOXEL</strong></a>')
        .replace('href="watch.html"','href="../"')
        .replace('<title>','<link rel="icon" href="../../mark.svg">\n<meta name="description" content="Eight procedural creature physics films, from a sun conure in flight to a meerkat digging a tunnel. Orbit the original voxel scenes in 3D.">\n<title>')
        .replace('#ffda64','#faff75').replace('#cfbbfa','#c3a5ff').replace('#16141d','#222323');
    const index=join(site,'index.html');
    await writeFile(index,html);
    return index;
}
