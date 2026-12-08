from edit import P,cap
cuts=[
 dict(name='tundra',src='/workspace/nativefilm/moving-tundra.mp4',count=225,over=cap('bio-tundra',3.3)),
 dict(name='woodland',src='/workspace/nativefilm/moving-woodland.mp4',count=225,over=cap('bio-woodland',3.3)),
 dict(name='habitat-atlas',src='/workspace/terrainfilm/habitat-atlas.mp4',count=900),
 dict(name='weather-map',src='/workspace/weatherfilm/regional-weather.mp4',count=900),
 dict(name='ice-section',src='/workspace/biomefilm/ice.mp4',count=450,over=[('ice-text',.12,.42,6.9,.38,5)]),
 dict(name='desert',src='/workspace/nativefilm/moving-desert.mp4',count=450,over=cap('bio-dunes')),
 dict(name='steppe',src='/workspace/nativefilm/steppe-master.mp4',count=450,over=cap('bio-steppe')),
 dict(name='plains',src='/workspace/nativefilm/moving-plains.mp4',count=450,over=cap('bio-plains')),
 dict(name='pond',src='/workspace/nativefilm/moving-river.mp4',count=225,ss=70,over=cap('bio-pond',3.3)),
 dict(name='clouds',src='/workspace/film_build/lapse/weather.mp4',count=900,over=cap('bio-storm')),
 ]
