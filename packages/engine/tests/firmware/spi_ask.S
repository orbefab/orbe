; An SPI master in mode 0 at fosc/2 asks a memory card for its status without a pause, as a card
; reader's library asks its reader. It clocks ten bytes with CS, PB2, high, starts the card with
; CMD0 and CMD8, and with CMD55 and ACMD41 until it is ready. Then it sends CMD13 and reads the answer,
; over and over, with CS high for a few cycles between. Every 64th time it reads block 0 instead,
; for which the card draws more, and toggles PB0 every 64 bytes of it. Every 16th sends the sum of the bytes it read on TXD at 2 Mbaud.
; While PD2, on its pull-up, reads low, each question toggles PB0.
; Data-space addresses, DS40002061B Table 31-1, SPCR and SPSR bits, section 19.5, and UCSR0A to
; UCSR0C bits, section 20.11.
#define PINB 0x23
#define DDRB 0x24
#define PORTB 0x25
#define PIND 0x29
#define PORTD 0x2B
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define UCSR0A 0xC0
#define UCSR0B 0xC1
#define UCSR0C 0xC2
#define UBRR0L 0xC4
#define UBRR0H 0xC5
#define UDR0 0xC6
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),2         ; CS, PB2, high
sbi IO(PORTD),2         ; PD2's pull-up
ldi r16,0x2F            ; PB0, CS, PB3 MOSI and PB5 SCK out
out IO(DDRB),r16
ldi r16,0x02            ; U2X0
sts UCSR0A,r16
ldi r16,0x06            ; UCSZ 8-bit, no parity, 1 stop
sts UCSR0C,r16
ldi r16,0
sts UBRR0H,r16
sts UBRR0L,r16
ldi r16,0x08            ; TXEN0
sts UCSR0B,r16
ldi r16,0x50            ; SPE and MSTR
out IO(SPCR),r16
ldi r16,0x01            ; SPI2X
out IO(SPSR),r16
ldi r18,0               ; the count
ldi r19,0               ; the sum
ldi r20,10
1: ldi r16,0xFF
rcall xfer
dec r20
brne 1b
ldi r21,0
ldi r26,0
ldi r27,0
ldi r22,0x95
ldi r16,0x40            ; CMD0
rcall ask
ldi r26,0x01
ldi r27,0xAA
ldi r22,0x87
ldi r16,0x48            ; CMD8
rcall ask
ldi r26,0
ldi r27,0
1: ldi r21,0
ldi r16,0x77            ; CMD55
rcall ask
ldi r21,0x40            ; HCS
ldi r16,0x69            ; ACMD41
rcall ask
tst r17
brne 1b
ldi r21,0
again:
mov r16,r18
andi r16,0x3F
breq block
ldi r16,0x4D            ; CMD13
rcall ask
next:
inc r18
mov r17,r18
andi r17,0x0F
brne 1f
sts UDR0,r19
1: sbis IO(PIND),2
sbi IO(PINB),0
rjmp again
; Reads block 0, its token and its CRC.
block:
ldi r16,0x51            ; CMD17
rcall command
1: rcall read
cpi r17,0xFE            ; the token
brne 1b
ldi r24,0x02            ; 514 bytes
ldi r25,0x02
1: rcall read
mov r16,r24
andi r16,0x3F
brne 2f
sbi IO(PINB),0          ; toggles PB0, eight times in all
2: subi r24,1
sbci r25,0
brne 1b
sbi IO(PORTB),2
rjmp next
; Sends command r16 with the argument bytes r21, 0, r26 and r27 and the CRC r22, and reads R1 into r17 and
; the byte after it.
ask:
rcall command
rcall read
rcall read
mov r23,r17
rcall read
mov r17,r23
sbi IO(PORTB),2
ret
command:
cbi IO(PORTB),2
rcall xfer
mov r16,r21
rcall xfer
ldi r16,0x00
rcall xfer
mov r16,r26
rcall xfer
mov r16,r27
rcall xfer
mov r16,r22
rjmp xfer
; Reads a byte into r17 and adds it to the sum.
read:
ldi r16,0xFF
rcall xfer
in r17,IO(SPDR)
add r19,r17
ret
; Sends r16.
xfer:
out IO(SPDR),r16
1: in r17,IO(SPSR)
sbrs r17,7
rjmp 1b
ret
