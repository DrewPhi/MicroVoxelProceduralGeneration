set -eu
export LP_NUM_THREADS=2
cd /workspace/film_build/lapse
if test "${1:-}" = test; then
    extra=(--width 960 --height 540 --capture sunset-scout.png)
else
    export FRONTIER_WEATHER_LAPSE=1 FRONTIER_WEATHER_STEP=.80 FRONTIER_FILM_DIR=/workspace/film_build/lapse/sunset FRONTIER_FILM_FRAMES=450 FRONTIER_FILM_RELIGHT=1
    extra=(--width 1280 --height 720 --capture sunset.png)
fi
/workspace/film_build/target/release/frontier --preset eroded --module-flora --seed 1601932663 --start-xz -9352,-80011 --weather regional --weather-day 183 --weather-hour 18.45 --day-length 5400 --weather-center -9352,-80011 --eye -9352,15.65,-80011 --target -9472,19.25,-80097 --capture-far 6000 --native-shading-filter off --voxel-filter off --msaa 1 --fov-y 47 "${extra[@]}"
