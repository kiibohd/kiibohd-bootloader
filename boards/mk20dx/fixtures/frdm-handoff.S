.syntax unified
.thumb
.section .text
.word 0x20002000
.word reset
.thumb_func
reset:
    ldr r0, =0x20001000
    ldr r1, =0x4b323044
    str r1, [r0]
1:  b 1b
.ltorg
.space 1100,0xa5
