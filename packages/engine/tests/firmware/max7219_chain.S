; An SPI master in mode 0 at fosc/4, the 4 MHz the Arduino SPI library starts at, drives a
; chain of two MAX7219s with PB2 as LOAD, as MD_MAX72XX does. It drives LOAD low, sends one
; 16-bit word for each part, the far part's first, then raises LOAD, which latches each word.
; It turns both parts on, scans all 8 digits at intensity 3, writes two rows to each, then
; raises PB0 and holds. Data-space addresses, DS40002061B Table 31-1, SPCR and SPSR bits,
; section 19.5. MAX7219 registers, Table 2.
#define DDRB 0x24
#define PORTB 0x25
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define IO(x) ((x) - 0x20)
.macro words far_a far_d near_a near_d
ldi r20,\far_a
ldi r21,\far_d
ldi r22,\near_a
ldi r23,\near_d
rcall frame
.endm
.section .text
.global main
main:
sbi IO(PORTB),2         ; LOAD, PB2, high
ldi r16,0x2D            ; PB0 done, PB2 LOAD, PB3 MOSI and PB5 SCK out
out IO(DDRB),r16
ldi r16,0x50            ; SPE and MSTR
out IO(SPCR),r16
words 0x0C,0x01,0x0C,0x01   ; normal operation
words 0x0B,0x07,0x0B,0x07   ; scan all 8 digits
words 0x0A,0x03,0x0A,0x03   ; intensity 3
words 0x01,0x81,0x01,0x18   ; row 1
words 0x02,0x3C,0x02,0xC3   ; row 2
sbi IO(PORTB),0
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
; Sends r16.
xfer:
out IO(SPDR),r16
1: in r17,IO(SPSR)
sbrs r17,7
rjmp 1b
ret
