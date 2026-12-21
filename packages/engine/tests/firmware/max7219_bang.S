; A sketch drives a chain of two MAX7219s by toggling port pins, as shiftOut and LedControl
; do: PB0 is the clock, PB1 the data and PB2 LOAD. Each bit sets PB1, then pulses PB0 high
; and low, most significant bit first. It drives LOAD low, sends one 16-bit word for each part,
; the far part's first, then raises LOAD, which latches each word. It turns both parts on,
; scans all 8 digits at intensity 3, writes two rows to each, then raises PB3 and holds. The
; third frame toggles PB4 before the fourth bit of each byte, a drive change on another pin in
; the middle of a byte. Data-space addresses, DS40002061B Table 31-1. MAX7219 registers,
; Table 2.
#define PINB 0x23
#define DDRB 0x24
#define PORTB 0x25
#define IO(x) ((x) - 0x20)
.macro words far_a far_d near_a near_d split
ldi r20,\far_a
ldi r21,\far_d
ldi r22,\near_a
ldi r23,\near_d
ldi r24,\split
rcall frame
.endm
.section .text
.global main
main:
sbi IO(PORTB),2         ; LOAD, PB2, high
ldi r16,0x1F            ; PB0 to PB4 out
out IO(DDRB),r16
words 0x0C,0x01,0x0C,0x01,0   ; normal operation
words 0x0B,0x07,0x0B,0x07,0   ; scan all 8 digits
words 0x0A,0x03,0x0A,0x03,1   ; intensity 3, with PB4 toggled inside each byte
words 0x01,0x81,0x01,0x18,0   ; row 1
words 0x02,0x3C,0x02,0xC3,0   ; row 2
sbi IO(PORTB),3
1: rjmp 1b
; LOAD low, then r20 r21 for the far part and r22 r23 for the near one, then LOAD high.
frame:
cbi IO(PORTB),2
mov r16,r20
rcall xfer
mov r16,r21
rcall xfer
mov r16,r22
rcall xfer
mov r16,r23
rcall xfer
sbi IO(PORTB),2
ret
; Sends r16, most significant bit first. With r24 set, toggles PB4 before the fourth bit.
xfer:
ldi r18,8
1: sbrc r16,7
sbi IO(PORTB),1
sbrs r16,7
cbi IO(PORTB),1
cpi r18,5
brne 2f
sbrc r24,0
sbi IO(PINB),4
2: sbi IO(PORTB),0
cbi IO(PORTB),0
lsl r16
dec r18
brne 1b
ret
