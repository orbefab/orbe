; A sketch drives a 74HC595 by toggling port pins, as shiftOut does: PB4 is SRCLK, PB3 SER,
; PB0 RCLK, PD2 SRCLR and PD3 OE. Each byte goes between a fall and a rise of RCLK, each bit
; set on PB3, then a pulse of PB4. In turn it latches 0xA5; shifts 0x3C, clears it with a
; pulse of SRCLR and latches the cleared register; latches 0xC3, then shifts 0xFF with SRCLR
; held low and latches what is left; latches 0x81 with OE high, then sets OE low; latches 0x0F
; sent least significant bit first; then holds. A wait of about 40 us follows each step.
; Data-space addresses, DS40002061B Table 31-1.
#define DDRB 0x24
#define PORTB 0x25
#define DDRD 0x2A
#define PORTD 0x2B
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),0         ; RCLK high
sbi IO(PORTD),2         ; SRCLR high
ldi r16,0x19            ; PB0, PB3 and PB4 out
out IO(DDRB),r16
ldi r16,0x0C            ; PD2 and PD3 out, OE low
out IO(DDRD),r16
ldi r16,0xA5
rcall msb
rcall wait
cbi IO(PORTB),0
ldi r16,0x3C
rcall send
cbi IO(PORTD),2
sbi IO(PORTD),2
sbi IO(PORTB),0
rcall wait
ldi r16,0xC3
rcall msb
cbi IO(PORTB),0
cbi IO(PORTD),2
ldi r16,0xFF
rcall send
sbi IO(PORTD),2
sbi IO(PORTB),0
rcall wait
sbi IO(PORTD),3
ldi r16,0x81
rcall msb
rcall wait
cbi IO(PORTD),3
rcall wait
cbi IO(PORTB),0
ldi r16,0x0F
ldi r18,8
1: sbrc r16,0
sbi IO(PORTB),3
sbrs r16,0
cbi IO(PORTB),3
sbi IO(PORTB),4
cbi IO(PORTB),4
lsr r16
dec r18
brne 1b
sbi IO(PORTB),0
rcall wait
1: rjmp 1b
; RCLK low, r16 most significant bit first, RCLK high.
msb:
cbi IO(PORTB),0
rcall send
sbi IO(PORTB),0
ret
; Sends r16, most significant bit first.
send:
ldi r18,8
1: sbrc r16,7
sbi IO(PORTB),3
sbrs r16,7
cbi IO(PORTB),3
sbi IO(PORTB),4
cbi IO(PORTB),4
lsl r16
dec r18
brne 1b
ret
; About 40 us at 16 MHz.
wait:
ldi r25,210
1: dec r25
brne 1b
ret
