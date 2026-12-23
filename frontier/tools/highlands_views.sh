# Shared by the viewer and game. Coordinates here use the viewer datum.
highlands_view() {
    case "$1" in
    narrows) seed=1122; eye=1536,-65,256; aim=1536,-47,384; light=-51,38 ;;
    spillway) seed=1036; eye=2112,-65,-128; aim=2112,-47,0; light=-57,23 ;;
    sandstone) seed=1213; eye=-1984,-65,-2432; aim=-1984,-47,-2304; light=-51,38 ;;
    keyhole) seed=1059; eye=-1408,-65,1664; aim=-1280,-47,1664; light=-51,38 ;;
    seaweed) seed=93; eye=-10.94,-93.12,721.31; aim=-9.94,-93.94,726.31; light=-61,58 ;;
    seagrass) seed=19; eye=32.88,-91.25,-426.75; aim=37.88,-92.06,-427.75; light=-61,58 ;;
    shallows) seed=93; eye=-1149,-93,548; aim=-1148,-101,566; light=-61,58 ;;
    swim) seed=93; eye=-1155,-94,551; aim=-1149,-94,550; light=-61,26 ;;
    surface) seed=93; eye=-1155,-95,551; aim=-1149,-87,550; light=-61,26 ;;
    lupines) seed=19; eye=-240.81,-58.38,46.94; aim=-234.81,-59.56,50.94; light=-132,29 ;;
    poppies) seed=19; eye=-301.62,-49.38,-96.88; aim=-295.62,-50.56,-92.88; light=-132,29 ;;
    meadow) seed=321; eye=352.06,89.56,678.75; aim=357.06,88.38,677.75; light=-132,29 ;;
    flutes) seed=567; eye=576,208,1152; aim=672,213,1152; light=-143,26 ;;
    pinnacle) seed=93; eye=-2560,576,1344; aim=-2048,574,1856; light=74,12 ;;
    monolith) seed=321; eye=-1600,512,-768; aim=-1088,510,-256; light=164,21 ;;
    skybridge) seed=554; eye=-448,256,-832; aim=-960,254,-320; light=-106,21 ;;
    outcrop) seed=93; eye=-1152.81,-88.75,563.62; aim=-1146.81,-89.81,562.62; light=-61,26 ;;
    marram) seed=19; eye=-239.50,-84.06,-156.81; aim=-233.50,-85.62,-157.81; light=-61,26 ;;
    sandbar) seed=19; eye=39.94,-85.75,-380.50; aim=33.94,-87.31,-379.50; light=-61,26 ;;
    forestbridge) seed=554; eye=1504,128,-448; aim=1404,131,-448; light=-42,22 ;;
    snowgate) seed=89; eye=992,148,1152; aim=892,164,952; light=-42,22 ;;
    seaarch) seed=321; eye=1024,32,448; aim=1124,39,248; light=140,24 ;;
    agave) seed=51; eye=-159.62,-41.62,-809.19; aim=-153.62,-42.06,-810.19; light=-92,33 ;;
    yucca) seed=51; eye=-256.12,-19.62,-731.62; aim=-250.12,-18.94,-732.62; light=-92,33 ;;
    archway) seed=51; eye=-441,-9,-207; aim=-341,3.4,-174.6; light=156,19 ;;
    dune) seed=51; eye=4,-87,-728; aim=0,-90,-743; light=-61,26 ;;
    cenote) seed=337; eye=-633.31,72.75,363; aim=-629.31,73.31,375; light=64,19 ;;
    vault) seed=337; eye=-827.12,-45.75,-262.19; aim=-823.12,-41.12,-250.19; light=64,19 ;;
    dripstone) seed=337; eye=8.31,-42,404.81; aim=20.31,-37.38,400.81; light=64,19 ;;
    strand) seed=19; eye=-172,-87,72; aim=-176,-90,57; light=-61,26 ;;
    cove) seed=44; eye=412,-87,968; aim=416,-90,983; light=-61,26 ;;
    lagoon) seed=93; eye=-1291.38,-64.56,912.62; aim=-1295.38,-63.25,900.62; light=-41,24 ;;
    arroyo) seed=44; eye=-1158.12,-21.81,-764.94; aim=-1146.12,-20.50,-768.94; light=-41,24 ;;
    ochre) seed=44; eye=-1218,13.19,-877.38; aim=-1230,14.50,-873.38; light=-41,24 ;;
    grotto) seed=44; eye=-1169.38,-72.06,-171.06; aim=-1181.38,-70.75,-167.06; light=-41,24 ;;
    timberline) seed=899; eye=-384,208,576; aim=-384,196,480; light=-52,30 ;;
    glacier) seed=567; eye=576,208,1152; aim=672,203,1152; light=38,30 ;;
    daybreak) seed=337; eye=-864,256,768; aim=-768,240,864; light=83,14 ;;
    caldera) seed=51; eye=1056,320,480; aim=1056,304,384; light=-52,14 ;;
    bridge) seed=51; eye=192,0,384; aim=288,-12,480; light=83,30 ;;
    portal) seed=337; eye=672,256,192; aim=768,268,192; light=38,30 ;;
    headland) seed=44; eye=384,-86,480; aim=480,-83,384; light=-7,12 ;;
    *) echo "Choose a Highlands view from narrows spillway sandstone keyhole seaweed seagrass shallows swim surface lupines poppies meadow flutes pinnacle monolith skybridge outcrop marram sandbar forestbridge snowgate seaarch agave yucca archway dune cenote vault dripstone strand cove lagoon arroyo ochre grotto timberline glacier daybreak caldera bridge portal headland" >&2; return 2 ;;
    esac
}
