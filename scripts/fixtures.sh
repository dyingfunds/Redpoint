#!/bin/bash
# Builds tests/fixtures. Run from the repo root.
set -e
F=tests/fixtures
rm -rf "$F"; mkdir -p "$F"
M=
put() { mkdir -p "$(dirname "$F/$M/$1")"; printf '%s\n' "$2" > "$F/$M/$1"; }
broken() { mkdir -p "$F/$M/$1"; touch "$F/$M/$1/.keep"; }  # a folder where a file should be: reads fail, like ENXIO
dmi() { put sys/class/dmi/id/sys_vendor LENOVO; put sys/class/dmi/id/product_version "$1"; put sys/class/dmi/id/product_name "$2"; mkdir -p "$F/$M/sys/devices/platform/thinkpad_acpi"; touch "$F/$M/sys/devices/platform/thinkpad_acpi/.keep"; }
bat() { local b=sys/class/power_supply/$1; shift; put $b/type Battery; while [ $# -gt 1 ]; do put "$b/$1" "$2"; shift 2; done; }
hw() { local d=sys/class/hwmon/$1; put $d/name "$2"; shift 2; while [ $# -gt 1 ]; do put "$d/$1" "$2"; shift 2; done; }
led() { put "sys/class/leds/$1/brightness" "$2"; put "sys/class/leds/$1/max_brightness" "$3"; }
fanproc() { printf 'status:\t\tenabled\nspeed:\t\t%s\nlevel:\t\t%s\ncommands:\tlevel <level> (<level> is 0-7, auto, disengaged, full-speed)\n' "$1" "$2" > "$F/$M/proc/acpi/ibm/fan"; }

# The real T14 Gen 2i, as read on 2026-12-02.
M=t14-gen2i
dmi "ThinkPad T14 Gen 2i" 20W1S2B31U
put sys/class/power_supply/AC/type Mains; put sys/class/power_supply/AC/online 0
bat BAT0 status Discharging capacity 81 energy_now 36640000 energy_full 45290000 energy_full_design 50450000 \
  power_now 15706000 voltage_now 11765000 voltage_min_design 11520000 cycle_count 644 \
  charge_control_start_threshold 0 charge_control_end_threshold 100 charge_start_threshold 0 charge_stop_threshold 100 \
  charge_behaviour "[auto] inhibit-charge force-discharge" manufacturer SMP model_name 5B10W51827 technology Li-poly
put sys/firmware/acpi/platform_profile balanced
put sys/firmware/acpi/platform_profile_choices "low-power balanced performance"
hw hwmon0 AC
hw hwmon1 acpitz temp1_input 52000
hw hwmon2 BAT0 in0_input 11733 power1_input 15980000
hw hwmon3 nvme temp1_input 34850 temp1_label Composite temp2_input 34850 temp2_label "Sensor 1"
hw hwmon6 thinkpad fan1_input 0 pwm1 255 pwm1_enable 2 temp1_input 52000 temp1_label CPU temp2_label GPU \
  temp3_input 26000 temp4_input 0 temp5_input 34000 temp6_input 52000 temp7_input 52000
broken sys/class/hwmon/hwmon6/temp2_input; broken sys/class/hwmon/hwmon6/temp8_input
hw hwmon7 coretemp temp1_input 51000 temp1_label "Package id 0" temp2_input 51000 temp2_label "Core 0" \
  temp3_input 51000 temp3_label "Core 1" temp4_input 51000 temp4_label "Core 2" temp5_input 48000 temp5_label "Core 3"
hw hwmon8 iwlwifi_1 temp1_input 44000
mkdir -p $F/$M/proc/acpi/ibm; fanproc 0 auto
printf 'status:\t\tnot supported\n' > $F/$M/proc/acpi/ibm/lcdshadow
put sys/module/thinkpad_acpi/parameters/fan_control N
put sys/bus/serio/devices/serio0/description "i8042 KBD port"
put sys/bus/serio/devices/serio1/description "i8042 AUX port"; put sys/bus/serio/devices/serio1/rate 100; put sys/bus/serio/devices/serio1/resolution 200
for f in "description:Synaptics pass-through" sensitivity:128 press_to_select:0 resolution:200 rate:100; do put "sys/bus/serio/devices/serio2/${f%%:*}" "${f#*:}"; done
led tpacpi::kbd_backlight 0 2; led tpacpi::lid_logo_dot 0 255; led platform::mute 0 1; led platform::micmute 0 1
led tpacpi::power 0 255; led tpacpi::thinklight 0 1; led input3::capslock 0 1

# Made up: an older ThinkPad with an internal and a swappable battery, no platform profile, and TLP setting limits.
M=two-batteries
dmi "ThinkPad T480" 20L5000AUS
bat BAT0 status Charging capacity 55 energy_now 13200000 energy_full 22000000 energy_full_design 24000000 \
  power_now 9000000 voltage_now 11400000 cycle_count 210 charge_control_start_threshold 40 charge_control_end_threshold 80 \
  manufacturer SMP model_name 01AV421 technology Li-poly
# This one counts in µAh, as some batteries do.
bat BAT1 status Unknown capacity 97 charge_now 2000000 charge_full 2050000 charge_full_design 2100000 \
  current_now 0 voltage_now 12100000 voltage_min_design 11100000 cycle_count 0 charge_control_start_threshold 0 \
  charge_control_end_threshold 100 charge_behaviour "auto [inhibit-charge]" manufacturer LGC technology Li-ion
hw hwmon0 coretemp temp1_input 48000 temp1_label "Package id 0" temp2_input 47000 temp2_label "Core 0"
hw hwmon1 thinkpad fan1_input 2240 temp1_input 47000 temp1_label CPU
mkdir -p $F/$M/proc/acpi/ibm; fanproc 2240 3
put sys/module/thinkpad_acpi/parameters/fan_control Y
for f in "description:Synaptics pass-through" sensitivity:200 speed:97 press_to_select:1; do put "sys/bus/serio/devices/serio1/${f%%:*}" "${f#*:}"; done
led tpacpi::kbd_backlight 1 2; led tpacpi::thinklight 1 1
put etc/tlp.d/50-mine.conf 'START_CHARGE_THRESH_BAT0=60
STOP_CHARGE_THRESH_BAT0=70'
put etc/tlp.conf '# TLP config
TLP_ENABLE=1
START_CHARGE_THRESH_BAT0=40
STOP_CHARGE_THRESH_BAT0="80"
#START_CHARGE_THRESH_BAT1=75
PLATFORM_PROFILE_ON_AC=performance'

# Made up: an AMD ThinkPad with no TrackPoint, no keyboard light, and the fan only in /proc.
M=no-trackpoint
dmi "ThinkPad E14 Gen 5" 21JR0001US
bat BAT0 status Full capacity 100 energy_now 47000000 energy_full 47000000 energy_full_design 47000000 power_now 0 \
  voltage_now 13000000 charge_control_end_threshold 100
put sys/firmware/acpi/platform_profile low-power
put sys/firmware/acpi/platform_profile_choices "low-power balanced balanced-performance performance"
hw hwmon0 k10temp temp1_input 55125 temp1_label Tctl temp3_input 40000 temp3_label Tccd1
mkdir -p $F/$M/proc/acpi/ibm; fanproc 3100 auto
put sys/bus/serio/devices/serio0/description "i8042 KBD port"
led platform::mute 1 1

# Made up: an X1 Carbon with the built-in privacy screen, switched on, and no battery fitted.
M=privacy-screen
dmi "ThinkPad X1 Carbon Gen 7" 20QD00KSUS
put sys/class/power_supply/AC/type Mains
put sys/firmware/acpi/platform_profile performance
put sys/firmware/acpi/platform_profile_choices "low-power balanced performance"
hw hwmon2 thinkpad fan1_input 4100 temp1_input 91000 temp1_label CPU
mkdir -p $F/$M/proc/acpi/ibm; fanproc 4100 full-speed
printf 'status:\t\t1\ncommands:\t0, 1\n' > $F/$M/proc/acpi/ibm/lcdshadow
for f in "description:TPPS/2 Elan TrackPoint" sensitivity:255 speed:0 press_to_select:0; do put "sys/bus/serio/devices/serio2/${f%%:*}" "${f#*:}"; done
led tpacpi::lid_logo_dot 255 255
