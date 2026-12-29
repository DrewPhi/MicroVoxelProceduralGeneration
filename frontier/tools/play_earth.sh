#!/usr/bin/env bash
# Earth defaults to manual checkpoints. Never replay Highlands edits on another source.
set -euo pipefail
caller=$PWD
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export FRONTIER_EARTH=1 FRONTIER_HIGHLANDS_SAVE=off
unset FRONTIER_PROJECT FRONTIER_STUDIO FRONTIER_EARTH_SPILLWAY FRONTIER_EARTH_DEMOLITION
if ! grep -aq FRONTIER_EARTH "${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}"; then
    echo 'Build the 6.8 release launcher first with ./eval quick launcher.' >&2
    exit 1
fi
case "${1:-}" in
    expedition|browse|nature|herd|hunt|flock|school)
        if ! grep -aq FRONTIER_EXPEDITION "${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}"; then
            echo 'Build the wildlife launcher with ./eval quick launcher' >&2
            exit 1
        fi ;;
    beetle|kingfisher|trout|creature|burrow)
        if ! grep -aq FRONTIER_DESKTOP_CREATURE "${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}"; then
            echo 'Build the creature-enabled launcher with ./eval quick launcher' >&2
            exit 1
        fi ;;
esac
case "${1:-}" in
    ship|jetski|rowboat)
        craft=$1
        shift
        if [[ ${1:-} == --seed ]]; then
            seed=${2:?expected --seed NUMBER}
            shift 2
        else
            seed=$(od -An -N4 -tu4 /dev/urandom | tr -d ' ')
        fi
        if [[ ! $seed =~ ^[0-9]{1,10}$ ]] || (( 10#$seed > 4294967295 )); then
            echo "Expected an unsigned 32-bit seed" >&2
            exit 2
        fi
        seed=$((10#$seed))
        for flag in "$@"; do
            if [[ $flag == --seed ]]; then
                echo "Put --seed NUMBER directly after $craft" >&2
                exit 2
            fi
        done
        echo "Earth ocean. Reopen with ./tools/play_earth.sh $craft --seed $seed" >&2
        unset FRONTIER_SKIP_TRIAL
        if [[ $craft == ship ]]; then
            export FRONTIER_SAIL_SAVE="${FRONTIER_SAIL_SAVE:-output/earth-ship/$seed.bin}"
        elif [[ $craft == rowboat ]]; then
            export FRONTIER_HULL_TRIAL=1 FRONTIER_OAR_HINGES=1 FRONTIER_BOARDING=1
            echo "Row with W/S, steer with A/D, V to swim or board, H to breach or patch, B to bail, F5/F9 to save or resume." >&2
        fi
        exec tools/play_highlands.sh "$craft" --seed "$seed" "$@" --player-edit off ;;
    bomb|demolition|hangar)
        if [[ $1 == demolition || $1 == hangar ]]; then
            if ! grep -aq FRONTIER_EARTH_DEMOLITION "${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}"; then
                echo 'Build the demolition range first with ./eval quick launcher' >&2
                exit 1
            fi
            export FRONTIER_EARTH_DEMOLITION=1
            if [[ $1 == hangar ]]; then
                export FRONTIER_EARTH_DEMOLITION=hangar
            fi
        fi
        shift
        strength=1
        if (( $# )) && [[ $1 != --* ]]; then
            strength=$1
            shift
        fi
        if [[ ! $strength =~ ^[1-9][0-9]*$ ]]; then
            echo 'Bomb strength must be a positive whole number. Example: ./tools/play_earth.sh bomb 250' >&2
            exit 2
        fi
        if ! grep -aq FRONTIER_BOMB_STRENGTH "${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}"; then
            echo 'Build the bomb tool first with ./eval quick launcher' >&2
            exit 1
        fi
        export FRONTIER_EARTH_BOMBS=1 FRONTIER_BOMB_STRENGTH="$strength"
        if [[ ${FRONTIER_EARTH_DEMOLITION:-} == hangar ]]; then
            if [[ ${1:-} != --seed ]]; then set -- --seed 44 "$@"; fi
            exec tools/play_highlands.sh random "$@" --start-xz 0,0 --player-edit off
        fi
        exec tools/play_highlands.sh random "$@" --player-edit off
        ;;
    cave|cavern|ravine|arch)
        view=$1
        shift
        if [[ ${1:-} == --seed ]]; then
            seed=${2:?expected --seed NUMBER}
            shift 2
        else
            seed=$(od -An -N4 -tu4 /dev/urandom | tr -d ' ')
        fi
        for flag in "$@"; do
            if [[ $flag == --seed ]]; then
                echo "Put --seed NUMBER directly after $view" >&2
                exit 2
            fi
        done
        scout=target/release/earth_sections
        for src in tools/earth_{find,sections}.rs world/src/{volume_fbm,earth,caverns,drainage,drainage_sparse,landforms}.rs; do
            if [[ ! -x $scout || $src -nt $scout ]]; then
                # Build the offline finder on demand. Keep startup independent
                # of Python, Cargo downloads and any saved survey.
                compiler=${RUSTC:-rustc}
                if [[ -z ${RUSTC:-} && -x target/phase0-rust/local/bin/rustc ]]; then
                    compiler=target/phase0-rust/local/bin/rustc
                fi
                "$compiler" -O --edition 2021 tools/earth_sections.rs -o "$scout.$$"
                mv -f -- "$scout.$$" "$scout"
                break
            fi
        done
        echo "Scouting $view. Reopen with ./tools/play_earth.sh $view --seed $seed" >&2
        pose=$("$scout" --find "$view" "$seed")
        read -r eye aim az el <<< "$pose"
        exec tools/play_highlands.sh high --seed "$seed" --eye "$eye" --target "$aim" --sun-azimuth "$az" --sun-elevation "$el" "$@" --player-edit off ;;
    glade) shift; set -- --seed 2715813613 --eye -6829,126.96,-36959 --target -6759.159885,111.316552,-36889.159885 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    palms) shift; set -- --seed 1718846597 --eye -33711,84.28,-40337 --target -33641.159885,68.636552,-40267.159885 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    cliffs) shift; set -- --seed 686158150 --eye -30551.065658,1309.11,25642.065658 --target -30618.978267,1281.257557,25709.978243 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    horn) shift; set -- --seed 3879538417 --eye 69811,2745.36,14613.833765 --target 69763.493796,2714.172671,14696.116886 --sun-azimuth 293 --sun-elevation 20 "$@" ;;
    arete) shift; set -- --seed 3879538417 --eye 71172.050662,2900.8,16432.014996 --target 71147.459671,2869.612671,16523.789907 --sun-azimuth 293 --sun-elevation 20 "$@" ;;
    headwall) shift; set -- --seed 3207388187 --eye -34370,1463.18,20266 --target -34465.012373,1431.992671,20266.000001 --sun-azimuth 293 --sun-elevation 20 "$@" ;;
    saddle) shift; set -- --seed 58588527 --eye -6607.934342,1753.24,-20682.065658 --target -6540.750448,1722.052671,-20749.249552 --sun-azimuth 293 --sun-elevation 20 "$@" ;;
    flowers) shift; set -- --seed 3744885251 --eye 11150,6.15,19104 --target 11219.840115,-9.493448,19173.840115 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    beetle|kingfisher|trout|creature)
        mode="$1"
        shift
        unset FRONTIER_BURROW FRONTIER_CREATURE_FILE FRONTIER_SWIMMER_FILE FRONTIER_FLYER_FILE
        unset FRONTIER_KINGFISHER FRONTIER_TROUT
        export FRONTIER_WALKERS='' FRONTIER_FOX=0 FRONTIER_CONURE=0 FRONTIER_KOI=0
        case "$mode" in
            kingfisher) export FRONTIER_KINGFISHER=1; type=fly ;;
            trout) export FRONTIER_TROUT=1; type=swim ;;
            beetle) type=walk ;;
            creature)
                type=walk
                case "${1:-}" in walk|fly|swim) type=$1; shift ;; esac
                file=${1:-}
                [[ $file == /* ]] || file=$caller/$file
                if [[ $# == 0 || ! -r $file || ! -f $file ]]; then
                    echo "Use tools/play_earth.sh creature [walk|fly|swim] path/to/animal.json" >&2
                    exit 2
                fi
                shift
                case "$type" in
                    fly) export FRONTIER_FLYER_FILE="$file" ;;
                    swim) export FRONTIER_SWIMMER_FILE="$file" ;;
                    walk) export FRONTIER_CREATURE_FILE="$file" ;;
                esac ;;
        esac
        case "$type" in
            swim)
                export FRONTIER_KOI=1
                set -- --seed 44 --eye -12976,-0.56,45056 --target -12976,-0.66,45059.2 --sun-azimuth 205 --sun-elevation 38 "$@" ;;
            fly)
                export FRONTIER_CONURE=1
                set -- --seed 3744885251 --eye 11150,6.15,19104 --target 11219.840115,-9.493448,19173.840115 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
            walk)
                export FRONTIER_WALKERS=custom
                set -- --seed 1270969192 --eye -10531.1308,122.8,-10001.26379 --target -10461.1308,101.8,-9931.26379 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
        esac ;;
    burrow)
        shift
        export FRONTIER_BURROW=1 FRONTIER_WALKERS=meerkat FRONTIER_FOX=0 FRONTIER_CONURE=0 FRONTIER_KOI=0
        set -- --seed 1270969192 --eye -10528.09,122.82,-9998.67 --target -10527.08,121.88,-10000.5 --sun-azimuth 298 --sun-elevation 34 "$@" ;;
    expedition)
        shift
        export FRONTIER_EXPEDITION=1 FRONTIER_EXPEDITION_SAVE=1
        if [[ ${1:-} == --fresh ]]; then
            shift
            export FRONTIER_EXPEDITION_SAVE=0
        fi
        if [[ ${1:-} == --species ]]; then
            if ! grep -aq FRONTIER_WILDLIFE_FILE "${FRONTIER_HIGHLANDS_BIN:-target/release/frontier}"; then
                echo 'Build the custom species launcher with ./eval quick launcher' >&2
                exit 1
            fi
            file=${2:?expected a wildlife JSON file}
            [[ $file = /* ]] || file=$caller/$file
            export FRONTIER_WILDLIFE_FILE="$file"
            shift 2
        fi
        exec tools/play_highlands.sh random "$@" --player-edit off ;;
    herd|hunt|nature|flock|school|browse)
        habitat=$1
        shift
        export FRONTIER_ECOLOGY=1 FRONTIER_FOX=0 FRONTIER_WALKERS= FRONTIER_KOI=0 FRONTIER_CONURE=0
        case "$habitat" in
            school)
                export FRONTIER_KOI=1
                set -- --seed 44 --eye -12976,-0.56,45056 --target -12976,-0.97,45059.5 --sun-azimuth 205 --sun-elevation 38 "$@" ;;
            hunt)
                export FRONTIER_WALKERS=fox,meerkat,meerkat,meerkat,meerkat
                set -- --seed 1270969192 --eye -10531.1308,122.8,-10001.26379 --target -10525.1308,121.2,-9995.26379 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
            flock)
                export FRONTIER_CONURE=1
                set -- --seed 3744885251 --eye 11150,6.15,19104 --target 11157,7.7,19111 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
            browse)
                # The normal controller can reach a low branch on this slope.
                export FRONTIER_WALKERS=deer
                set -- --seed 2715813613 --eye -6944.911559279994,106.11875,-36847.89375 --target -6944.911559279994,105.74875,-36851.34375 --fov-y 35 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
            herd|nature)
                export FRONTIER_WALKERS=deer,deer,deer,deer,deer,deer
                if [[ $habitat == nature ]]; then export FRONTIER_CONURE=1; fi
                set -- --seed 3744885251 --eye 11151.8271,6.3125,19224.0745 --target 11155.5142,5.0125,19228.5517 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
        esac ;;
    companions|pack|wildlife)
        default_foxes=1
        if [[ $1 == pack ]]; then default_foxes=16; fi
        if [[ $1 == wildlife ]]; then
            export FRONTIER_WALKERS="${FRONTIER_WALKERS:-meerkat,fox,humanoid,deer,spider}"
        fi
        shift
        export FRONTIER_CONURE="${FRONTIER_CONURE:-1}" FRONTIER_FOX="${FRONTIER_FOX:-$default_foxes}"
        set -- --seed 1270969192 --eye -10531.1308,122.8,-10001.26379 --target -10461.1308,101.8,-9931.26379 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    koi)
        shift
        export FRONTIER_KOI="${FRONTIER_KOI:-1}"
        set -- --seed 44 --eye -12976,-0.56,45056 --target -12976,-0.66,45059.2 --sun-azimuth 205 --sun-elevation 38 "$@" ;;
    understory) shift; set -- --seed 405369648 --eye 38093,133.21,-38881 --target 38162.840115,117.566552,-38811.159885 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    treetops) shift; set -- --seed 2715813613 --eye -6829,147.96,-36959 --target -6764.914362,105.698174,-36894.914362 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    spillway)
        shift
        export FRONTIER_EARTH_SPILLWAY=1
        # Older Earth waterfall checkpoints use the original watershed.
        # Preserve the seed-12 camera only for the original scenic shortcut.
        if [[ ${1:-} != --seed ]]; then
            set -- --seed 12 --eye -1532,209,-22528 --target -1530,201,-22531 --sun-azimuth 310 --sun-elevation 50 "$@"
        fi
        exec tools/play_highlands.sh waterfall "$@" --player-edit off ;;
    waterfall) shift; exec tools/play_highlands.sh waterfall "$@" --player-edit off ;;
    -h|--help) echo "Usage: tools/play_earth.sh [ship|rowboat|jetski|bomb|demolition|hangar|cave|cavern|ravine|arch|glade|palms|cliffs|horn|arete|headwall|saddle|flowers|beetle|kingfisher|trout|creature [walk|fly|swim] FILE|burrow|companions|pack|wildlife|herd|hunt|nature|flock|school|browse|expedition|koi|understory|treetops|waterfall|spillway|fjord|divide|estuary|plains|canyon|forest|taiga|desert|rainforest|savanna|tundra|marsh|autumn|spires|bloom|heather|scarlet|poppy|lupine|gorge|basin|canopy|needles|channels|summit|alpine|confluence|riverbend|lagoon|basalt|trough|rainshadow|isles|glen|barrens|icefield|vents|stacks|karst|mesa|sound|reef|caldera|erg|shingle|mineral|heath|cirque|delta|salt|grove|highpass|crater|inland|narrows|rolling|prairie|foothills|meadow|steppe|plateau|highland|--seed NUMBER] [game flags]"
        echo "Use bomb [strength] to multiply blast volume (positive integer, default 1). Press G to throw and G again to detonate."
        echo "Use demolition [strength] [--seed NUMBER] for a timber lookout or hangar for a parked DA62 and 64 roof panels."
        echo "Press 0 to build, then K for corners or U to bore. F4 fires the practice charge outside the cockpit."
        echo "Strength scales thrown bombs and the lookout charge. The hangar charge stays at 125×."
        echo "Use cave, cavern, ravine or arch followed by optional --seed NUMBER to scout a procedural site."
        echo "Use expedition [--fresh] [--species FILE] [--seed NUMBER] to find wildlife or nature to watch a herd and a flock in a meadow."
        echo "Use browse to watch a deer feeding from a low tree branch."
        echo "Interactive expeditions save on exit. Use the same seed to resume or --fresh to skip the automatic slot."
        echo "Hold Q to zoom. F toggles walking. F2 selects an animal, arrow keys steer it and F1 releases it."
        exit 0 ;;
    riverbend) shift; set -- --seed 320298054 --eye 38236.475431,637.2,72784.199892 --target 38258.766728,586.385115,72701.007669 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    lagoon) shift; set -- --seed 3685010356 --eye -8534.524569,637.2,37897.199892 --target -8512.233272,586.385115,37814.007669 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    basalt) shift; set -- --seed 1393500324 --eye 17664,302,-12648 --target 17663.999992,271.03815,-12743.086086 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    trough) shift; set -- --seed 3997175497 --eye -27278,1320.44,43520 --target -27373.086086,1289.47815,43520.000001 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    rainshadow) shift; set -- --seed 1720973128 --eye -10636,418.2,-13850 --target -10732.042913,390.347557,-13849.999999 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    isles) shift; set -- --seed 272935490 --eye 80919.800108,669.32,-691.475431 --target 81002.992331,618.505115,-713.766721 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    glen) shift; set -- --seed 3685010356 --eye 4080.307436,616.82,40914 --target 3997.131831,588.967557,40962.021448 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    barrens) shift; set -- --seed 1426537707 --eye 70488.985004,1936.3,-77446.050662 --target 70396.214678,1908.447557,-77421.192929 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    icefield) shift; set -- --seed 4144516347 --eye 8704,1076.88,31602 --target 8703.999992,1045.91815,31506.913914 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    vents) shift; set -- --seed 2110009095 --eye -67111,637.2,-43102.692564 --target -67067.936529,586.385115,-43177.280672 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    stacks) shift; set -- --seed 3744885251 --eye 11008,202,18936 --target 11008,171.03815,19031.086086 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    karst) shift; set -- --seed 2305827725 --eye -18996,632.31,40732.74337 --target -19043.54304,601.348147,40650.396406 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    mesa) shift; set -- --seed 3685010356 --eye -5218.675324,782.2,51417.675324 --target -5150.762727,754.347557,51349.762727 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    sound) shift; set -- --seed 2746170597 --eye -24320,302,-38552 --target -24320,271.03815,-38456.913914 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    reef) shift; set -- --seed 2573564386 --eye 16271.800108,901.266667,41418.524569 --target 16345.961786,837.195101,41398.653006 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    caldera) shift; set -- --seed 906226444 --eye -5859.25663,601.66,40756 --target -5932.760893,548.781215,40798.437693 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    erg) shift; set -- --seed 1270969192 --eye -10531.13080,633.56000,-10001.26379 --target -10577.67220,596.09934,-10081.45479 --sun-azimuth 75 --sun-elevation 11 "$@" ;;
    shingle) shift; set -- --seed 2617180907 --eye -60364,319.06,19171.25663 --target -60316.45696,288.098147,19253.6036 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    mineral) shift; set -- --seed 2573564386 --eye 15571.800108,950.283333,41618.524569 --target 15644.40896,884.333065,41599.069085 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    heath) shift; set -- --seed 2715813613 --eye -6829,222.96,-36959 --target -6760.69873,197.078095,-36890.69873 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    cirque) shift; set -- --seed 3685010356 --eye 6468.833765,2778.42,50264 --target 6552.009365,2750.567557,50215.978537 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    delta) shift; set -- --seed 1669405314 --eye -90147,637.2,2952 --target -90147.000008,586.385115,2865.87307 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    salt) shift; set -- --seed 225791927 --eye -1484,596.4,-36067.25663 --target -1442.394125,540.940048,-36139.320106 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    grove) shift; set -- --seed 3387087919 --eye -13648,445.46,-3587 --target -13578.159885,429.816552,-3517.159885 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    highpass) shift; set -- --seed 1393151114 --eye 523.050662,1528.18,-37844.985004 --target 498.192947,1500.327557,-37752.214672 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    crater) shift; set -- --seed 4080161232 --eye 13795.25663,432.81,-1076 --target 13877.603594,401.84815,-1123.543049 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    inland) shift; set -- --seed 1335306987 --eye 30210.00000,166.00000,19220.00000 --target 30128.88198,152.08269,19163.20057 --sun-azimuth 124 --sun-elevation 23 "$@" ;;
    narrows) shift; set -- --seed 3685010356 --eye 16302.985004,1146.266667,36582.949338 --target 16221.252093,1092.973993,36604.849603 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    summit) shift; set -- --seed 1704218804 --eye -18836.94192,2540,-2873 --target -18754.59495,2509.03815,-2825.45696 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    alpine) shift; set -- --seed 669079165 --eye 40647,1269.69,-2932 --target 40647,1245.497807,-2834.970427 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    confluence) shift; set -- --seed 1293963479 --eye 51196,430.8,39997.66679 --target 51235.072934,368.404296,40065.343096 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    fjord) shift; set -- --seed 3207388187 --eye -37661.050662,527.8,23923.985004 --target -37636.192919,499.947557,23831.214678 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    divide) shift; set -- --seed 274760300 --eye -30720,2975.56,-63090 --target -30720,2944.59815,-62994.913914 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    estuary) shift; set -- --seed 4239442645 --eye -15122.524569,1102.933333,-68195.199892 --target -15104.416566,1031.483732,-68127.619908 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    plains) shift; set -- --seed 3643886052 --eye -27931,319.31,-51588 --target -27931,295.117807,-51490.970427 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    canyon) shift; set -- --seed 3685010356 --eye 4916.050662,1777.61,48796.014996 --target 4891.192947,1749.757557,48888.785328 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    forest) shift; set -- --seed 1718846597 --eye -33306,92.21,-40607 --target -33238.750149,61.308301,-40539.750149 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    taiga) shift; set -- --seed 3207388187 --eye -25226.324676,732.39,14029.675324 --target -25294.237267,704.537557,13961.762721 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    desert) shift; set -- --seed 1426537707 --eye 65144.065658,1286.24,-82061.934342 --target 65211.978255,1258.387557,-81994.021745 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    rainforest) shift; set -- --seed 2002143298 --eye 52977,570.51,70576 --target 52977,542.657557,70672.042913 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    savanna) shift; set -- --seed 3101309873 --eye -10079,70.4,31966 --target -10009.363576,53.035182,32035.636424 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    tundra) shift; set -- --seed 3905815568 --eye -73819.324676,425.64,64581.324676 --target -73887.237285,397.787557,64649.237261 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    marsh) shift; set -- --seed 310502663 --eye -7112.475431,637.2,66946.800108 --target -7134.766703,586.385115,67029.992337 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    autumn) shift; set -- --seed 3685010356 --eye 10816.050662,1557.24,35796.014996 --target 10791.192947,1529.387557,35888.785328 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    spires) shift; set -- --seed 320298054 --eye 49002.934342,1428.19,66854.065658 --target 48935.402911,1398.541827,66921.597071 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    bloom) shift; set -- --seed 3744885251 --eye 10942,57.9,19040 --target 11005.003676,12.50095,19103.003676 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    heather) shift; set -- --seed 1669405314 --eye -74111.692564,528.08,28412 --target -74194.868169,500.227557,28363.978552 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    scarlet) shift; set -- --seed 1006321518 --eye 78719.692564,769.51,-37393 --target 78802.868163,741.657557,-37441.021463 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    poppy) shift; set -- --seed 1284063008 --eye 81455,491.82,-8678.692564 --target 81406.978546,463.967557,-8761.868163 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    lupine) shift; set -- --seed 3744885251 --eye 11146,15.02,19198 --target 11210.085638,-27.241826,19262.085638 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    gorge) shift; set -- --seed 3207388187 --eye -38003.065658,1788.8,16379.065658 --target -38070.978267,1760.947557,16446.978243 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    basin) shift; set -- --seed 1006321518 --eye 76875,637.2,-38433 --target 76961.12693,586.385115,-38433.000004 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    canopy) shift; set -- --seed 1770764083 --eye -59434,362.59,-16460 --target -59368.438201,325.129341,-16394.438201 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    needles) shift; set -- --seed 3879538417 --eye 69811,2605.36,14613.833765 --target 69762.978526,2577.507557,14697.009359 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    channels) shift; set -- --seed 1970660060 --eye -56191.692564,637.2,8592 --target -56266.280678,586.385115,8548.936544 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    rolling) shift; set -- --seed 1441787897 --eye -39021,779.58,-34799.307436 --target -39069.021474,751.727557,-34716.131842 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    prairie) shift; set -- --seed 2071347166 --eye 36670,336.78,-36772 --target 36739.16548,315.988831,-36702.83452 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    foothills) shift; set -- --seed 3207388187 --eye -33925.307436,495.26,19726 --target -33842.131831,467.407557,19774.021454 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    meadow) shift; set -- --seed 320298054 --eye 58080.692564,586.76,65281 --target 58163.868163,558.907557,65232.978537 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    steppe) shift; set -- --seed 320298054 --eye 47396,2744.923333,82941 --target 47472.15813,2680.116395,82940.999997 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    plateau) shift; set -- --seed 3535068762 --eye 7014.675324,605.51,-30064.675324 --target 6946.762715,577.657557,-29996.762739 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
    highland) shift; set -- --seed 3685010356 --eye 15831.934342,1704.86,49440.934342 --target 15764.021751,1677.007557,49373.021739 --sun-azimuth 298 --sun-elevation 24 "$@" ;;
esac
exec tools/play_highlands.sh random "$@" --player-edit off
