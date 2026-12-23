# Tk owns the window and clipboard. The worker accepts a six-digit seed
# and replies with eleven validated color literals.
package require Tk 8.6
wm title . "Swatch"
wm minsize . 710 370
. configure -bg #f7f7f5
set ink #17191e
set muted #5f626b
font create title -family [font actual TkDefaultFont -family] -size 22 -weight bold
font create mono -family [font actual TkFixedFont -family] -size 10
font create small -family [font actual TkDefaultFont -family] -size 10
set stops {50 100 200 300 400 500 600 700 800 900 950}
set seed #3158df
set status "Loading the palette…"
set colors {}
proc request {} {
    global seed status
    set value [string trim $seed]
    if {![regexp {^#?([a-fA-F0-9]{6})$} $value -> rgb]} {
        set status "Enter six hex digits, for example #3158df"
        return
    }
    set seed #[string tolower $rgb]
    set status "Choose a swatch to copy its hex code"
    puts stdout $seed
    flush stdout
}
proc choose {} {
    global seed
    set selected [tk_chooseColor -initialcolor [.head.pick cget -background] -title "Choose a base color"]
    if {$selected ne ""} {set seed $selected; request}
}
proc save {text note} {
    global status
    clipboard clear
    clipboard append -- $text
    set status $note
}
proc paint {encoded args} {
    global colors stops
    set css [encoding convertfrom utf-8 [binary decode base64 $encoded]]
    .foot.copy configure -command [list save $css "Copied 11 CSS variables"]
    set colors $args
    .head.pick configure -background [lindex $args 5] -activebackground [lindex $args 5]
    foreach stop $stops color $args {
        .ramp.c$stop configure -background $color -activebackground $color \
            -command [list save $color "Copied $color"]
    }
    .foot.copy configure -state normal
}
proc action {path text cmd} {
    button $path -text $text -font small -relief flat -bd 0 -padx 14 -pady 7 \
        -bg #17191e -fg white -activebackground #363940 -activeforeground white \
        -highlightthickness 1 -highlightbackground #f7f7f5 -command $cmd -cursor hand2
}
foreach f {head ramp foot} {frame .$f -bg #f7f7f5}
pack .head -fill x -padx 28 -pady {24 22}
pack .foot -side bottom -fill x -padx 28 -pady {18 24}
pack .ramp -expand 1 -fill both -padx 28
label .head.name -text Swatch -font title -bg #f7f7f5 -fg $ink -pady 0
pack .head.name -side left
action .head.make "Generate" request
pack .head.make -side right
entry .head.seed -width 9 -textvariable seed -justify center -font mono -relief flat \
    -highlightthickness 1 -highlightbackground #d9dae0 -bg white -fg $ink
pack .head.seed -side right -padx 8 -ipady 7
bind .head.seed <Return> request
action .head.pick "  " choose
.head.pick configure -background $seed -padx 12
pack .head.pick -side right
label .head.lbl -text "Base color" -font small -bg #f7f7f5 -fg $muted
pack .head.lbl -side right -padx 8
set col 0
foreach stop $stops {
    button .ramp.c$stop -relief flat -bd 0 -width 1 -height 8 -highlightthickness 0 \
        -cursor hand2 -bg #e3e4e6
    label .ramp.l$stop -text $stop -font mono -bg #f7f7f5 -fg $muted
    grid .ramp.c$stop -row 0 -column $col -sticky nsew
    grid .ramp.l$stop -row 1 -column $col -pady {8 0}
    grid columnconfigure .ramp $col -weight 1 -uniform colors
    incr col
}
grid rowconfigure .ramp 0 -weight 1
action .foot.copy "Copy CSS" {}
.foot.copy configure -state disabled
pack .foot.copy -side right
label .foot.status -textvariable status -font small -bg #f7f7f5 -fg $muted
pack .foot.status -side left
bind . <Escape> {destroy .}
request
